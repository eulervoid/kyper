//! What a player puts together on the LOADOUT tab (`docs/PLAN.md` §11.4, §11.8): a
//! [`LoadoutDraft`], the ship with its slots and the hold.
//!
//! A draft only holds what the stash has ([`LoadoutDraft::held_by`]), and what it holds is not
//! spare ([`LoadoutDraft::spare_count`]), so each thing is in one place: in the stash, in the
//! hold or on the ship. No slot of the ship's own is ever empty: without a part of the player's
//! it has the free ship's ([`Fitted::Free`]). Still a draft may be unfinished, unlike a
//! [`Loadout`]: it may draw too much power or have too small a hold for a while. The
//! [`DraftProblem`]s say what is left to do. Whenever a draft can fly, it becomes the profile's
//! loadout ([`LoadoutDrafts::set`]), so the profile keeps the last one that did; Launch and
//! Ready wait for every draft to fly.
//!
//! A slot remembers the condition of its part. Once the stash has none like it any more (it broke
//! in the match, or was repaired) a whole one takes its place if there is one, as in
//! `Stash::fit`, and otherwise the free part.

use std::collections::BTreeMap;

use bevy::prelude::*;
use kyper_net::protocol::ProfileRequest;
use kyper_profile::{Stash, repair_cost};
use kyper_sim::fitting::{Engine, FittingError, Segment, Spine};
use kyper_sim::prelude::*;

use super::profiles::Profiles;

/// What the players changed on their loadouts, by their place among the players. A player who
/// changed nothing yet has no entry: their draft follows their profile, which a server may
/// still be settling after a match.
#[derive(Resource, Default)]
pub(super) struct LoadoutDrafts(BTreeMap<usize, LoadoutDraft>);

impl LoadoutDrafts {
    pub(super) fn clear(&mut self) {
        self.0.clear();
    }

    /// The draft of `player`, once their profile is there.
    pub(super) fn get(&self, player: usize, profiles: &Profiles) -> Option<LoadoutDraft> {
        let profile = profiles.get(player)?;
        Some(match self.0.get(&player) {
            Some(changed) => changed.held_by(&profile.stash),
            None => LoadoutDraft::of(&profile.loadout).held_by(&profile.stash),
        })
    }

    /// Changes the draft of `player`, and their profile's loadout if the draft can fly.
    pub(super) fn set(&mut self, player: usize, draft: LoadoutDraft, profiles: &mut Profiles) {
        let Some(profile) = profiles.get(player) else {
            return;
        };
        let draft = draft.held_by(&profile.stash);
        let loadout = draft.loadout(&profiles.hold_config, &profiles.modules);
        self.0.insert(player, draft);
        // Even if the profile has it already: once joined, an earlier request may be on its way.
        if let Ok(loadout) = loadout {
            profiles.change(player, [ProfileRequest::SetLoadout(Box::new(loadout))]);
        }
    }

    /// Repairs `parts` of the stash of `player`, whose draft is `repaired` then; does nothing
    /// if the credits don't pay for all of them.
    pub(super) fn repair(
        &mut self,
        player: usize,
        parts: Vec<DamagedPart>,
        repaired: LoadoutDraft,
        profiles: &mut Profiles,
    ) {
        let credits = profiles
            .get(player)
            .map_or(0, |profile| profile.stash.credits());
        if parts.is_empty() || credits < repair_costs(&parts) {
            return;
        }
        let loadout = repaired.loadout(&profiles.hold_config, &profiles.modules);
        let set_loadout = loadout
            .ok()
            .map(|loadout| ProfileRequest::SetLoadout(Box::new(loadout)));
        // As it is, not only what the stash holds by now: once joined, the server has yet to
        // repair them.
        self.0.insert(player, repaired);
        let repairs = parts.into_iter().map(ProfileRequest::Repair);
        profiles.change(player, repairs.chain(set_loadout));
    }
}

/// What repairing all of `parts` costs.
pub(super) fn repair_costs(parts: &[DamagedPart]) -> u64 {
    parts.iter().copied().map(repair_cost).sum()
}

/// All damaged parts of `stash`, those the loadout takes included.
pub(super) fn all_damaged_parts(stash: &Stash) -> Vec<DamagedPart> {
    stash
        .damaged_parts()
        .flat_map(|part| {
            let count = stash.count(Thing::DamagedPart(part));
            std::iter::repeat_n(part, count as usize)
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct LoadoutDraft {
    /// Not checked yet, unlike a [`LoadoutFitting`]'s.
    own_parts: OwnParts,
    /// Out of the stash; the ship flies with the free cannon without one.
    own_weapon: Option<WeaponKind>,
    /// What the hold takes in.
    pub(super) carried: Gear,
}

/// What is in a slot.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Fitted {
    /// The free ship's part or cannon, which isn't in the stash and is never lost.
    Free(Thing),
    /// Out of the stash.
    Own(Thing),
}

impl Fitted {
    pub(super) fn thing(self) -> Thing {
        match self {
            Fitted::Free(thing) | Fitted::Own(thing) => thing,
        }
    }
}

/// Between the bow and the core, or between the core and the stern.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Section {
    Fore,
    Aft,
}

/// A segment, by its section and its index there, front to back. The last one aft is
/// [`OwnParts::last_segment`], unless that is left off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct SegmentSlot {
    pub(super) section: Section,
    pub(super) index: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Flank {
    Left,
    Right,
}

/// A place on the ship that takes one thing.
///
/// A frame's flanks are two slots, not one mirrored one: each slot holds one thing, so every
/// move between stash and ship is one thing going one way, and a single spare engine is of
/// use. A ship with unlike flanks is valid (`Segment::Frame` has both sides); the tab warns that
/// it pulls to one side ([`LoadoutDraft::is_lopsided`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ShipSlot {
    Weapon,
    Bow,
    /// The jets on the bow's flanks: a pair is one module.
    BowJets,
    /// A frame segment or cargo pod. Taking it off takes it out of the ship, but for the last one
    /// aft, where the free pod comes back.
    Segment(SegmentSlot),
    FlankEngine(SegmentSlot, Flank),
    /// Where a new segment goes, next to the core, while the core allows another.
    NewSegment(Section),
    Core,
    Stern,
    SternEngine,
    /// The jets on the stern's flanks.
    SternJets,
}

impl ShipSlot {
    pub(super) fn name(self) -> &'static str {
        match self {
            ShipSlot::Weapon => "WEAPON",
            ShipSlot::Bow => "BOW",
            ShipSlot::BowJets => "BOW JETS",
            ShipSlot::Segment(_) => "SEGMENT",
            ShipSlot::FlankEngine(_, Flank::Left) => "LEFT ENGINE",
            ShipSlot::FlankEngine(_, Flank::Right) => "RIGHT ENGINE",
            ShipSlot::NewSegment(_) => "NEW SEGMENT",
            ShipSlot::Core => "CORE",
            ShipSlot::Stern => "STERN",
            ShipSlot::SternEngine => "STERN ENGINE",
            ShipSlot::SternJets => "STERN JETS",
        }
    }
}

/// Why a draft can't fly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DraftProblem {
    OverPowerBudget {
        draw: u32,
        budget: u32,
    },
    TooLong {
        segments: usize,
        max: usize,
    },
    /// The hold takes in more than it can hold.
    HoldTooSmall,
}

impl DraftProblem {
    /// The slot it is about; `None` if it is the hold.
    pub(super) fn slot(self) -> Option<ShipSlot> {
        match self {
            DraftProblem::OverPowerBudget { .. } | DraftProblem::TooLong { .. } => {
                Some(ShipSlot::Core)
            }
            DraftProblem::HoldTooSmall => None,
        }
    }
}

/// A segment of this kind with nothing on its flanks, if `module` is one.
fn new_segment(module: Module, condition: ConditionPercent) -> Option<OwnSegment> {
    match module {
        Module::Frame => Some(OwnSegment::Frame {
            left: None,
            right: None,
        }),
        Module::CargoPod => Some(OwnSegment::CargoPod(condition)),
        Module::Bow(_) | Module::Core(_) | Module::Stern | Module::Engine(_) | Module::Jets(_) => {
            None
        }
    }
}

fn segment_thing(segment: OwnSegment) -> Thing {
    match segment {
        OwnSegment::Frame { .. } => Thing::Module(Module::Frame),
        OwnSegment::CargoPod(condition) => Thing::of_module(Module::CargoPod, condition),
    }
}

/// Substances a step moves between the stash and the hold: they come by the hundred.
pub(super) const SUBSTANCES_PER_STEP: u32 = 10;

/// How many of `thing` a step moves between the stash and the hold, at most.
fn step_count(thing: Thing) -> u32 {
    match thing {
        Thing::Substance(_) => SUBSTANCES_PER_STEP,
        Thing::Item(_)
        | Thing::Weapon(_)
        | Thing::Module(_)
        | Thing::DamagedPart(_)
        | Thing::Valuable(_)
        | Thing::Material(_) => 1,
    }
}

impl LoadoutDraft {
    pub(super) fn of(loadout: &Loadout) -> Self {
        Self {
            own_parts: loadout.fitting.own_parts().clone(),
            own_weapon: loadout.own_weapon,
            carried: loadout.carried.clone(),
        }
    }

    /// The draft without what `stash` lacks. The hold comes first, then the ship.
    fn held_by(&self, stash: &Stash) -> Self {
        let mut held = self.clone();
        held.carried = Gear::default();
        for (thing, count) in self.carried.entries() {
            let left = stash
                .count(thing)
                .saturating_sub(held.carried.count_of(thing));
            held.carried.add(thing, count.min(left));
        }
        let mut fitted = held.carried.clone();
        let mut is_held = |thing: Thing| {
            let is_held = fitted.count_of(thing) < stash.count(thing);
            if is_held {
                fitted.push(thing);
            }
            is_held
        };
        held.own_parts.retain(&mut is_held);
        held.own_weapon = held.own_weapon.filter(|&kind| is_held(Thing::Weapon(kind)));
        held
    }

    /// The draft with the free ship's parts and cannon in every slot, and nothing else on it.
    pub(super) fn all_free(&self) -> Self {
        Self {
            carried: self.carried.clone(),
            ..Self::of(&Loadout::default())
        }
    }

    /// The ship's modules, own and free.
    pub(super) fn spine(&self) -> Spine {
        self.own_parts.spine()
    }

    /// The condition of the parts of [`Self::spine`].
    pub(super) fn conditions(&self) -> FittedConditions {
        self.own_parts.conditions()
    }

    fn segments(&self, section: Section) -> &Vec<OwnSegment> {
        match section {
            Section::Fore => &self.own_parts.fore,
            Section::Aft => &self.own_parts.aft,
        }
    }

    fn segments_mut(&mut self, section: Section) -> &mut Vec<OwnSegment> {
        match section {
            Section::Fore => &mut self.own_parts.fore,
            Section::Aft => &mut self.own_parts.aft,
        }
    }

    /// Whether `slot` is the place of [`OwnParts::last_segment`].
    fn is_last(&self, slot: SegmentSlot) -> bool {
        slot.section == Section::Aft && slot.index == self.own_parts.aft.len()
    }

    fn own_segment(&self, slot: SegmentSlot) -> Option<OwnSegment> {
        if self.is_last(slot) {
            return match self.own_parts.last_segment {
                LastSegment::FreePod | LastSegment::LeftOff => None,
                LastSegment::Own(segment) => Some(segment),
            };
        }
        self.segments(slot.section).get(slot.index).copied()
    }

    fn own_segment_mut(&mut self, slot: SegmentSlot) -> Option<&mut OwnSegment> {
        if self.is_last(slot) {
            return match &mut self.own_parts.last_segment {
                LastSegment::FreePod | LastSegment::LeftOff => None,
                LastSegment::Own(segment) => Some(segment),
            };
        }
        self.segments_mut(slot.section).get_mut(slot.index)
    }

    /// The damaged part in `slot`.
    pub(super) fn damaged_part_in(&self, slot: ShipSlot) -> Option<DamagedPart> {
        match self.thing_in(slot)? {
            Thing::DamagedPart(part) => Some(part),
            Thing::Item(_)
            | Thing::Weapon(_)
            | Thing::Module(_)
            | Thing::Valuable(_)
            | Thing::Material(_)
            | Thing::Substance(_) => None,
        }
    }

    /// The damaged parts on the ship.
    pub(super) fn damaged_parts(&self) -> Vec<DamagedPart> {
        let slots = self.slots().into_iter();
        slots
            .filter_map(|slot| self.damaged_part_in(slot))
            .collect()
    }

    /// The draft with the part in `slot` repaired.
    pub(super) fn repaired(&self, slot: ShipSlot) -> Self {
        self.damaged_part_in(slot)
            .and_then(|part| self.with_own(slot, Thing::Module(part.module)))
            .map_or_else(|| self.clone(), |(draft, _)| draft)
    }

    /// Every slot, front to back; the jets and the weapon after what they sit on.
    pub(super) fn slots(&self) -> Vec<ShipSlot> {
        let segments = |section: Section| {
            let last = match (section, self.own_parts.last_segment) {
                (Section::Fore, _) | (Section::Aft, LastSegment::LeftOff) => 0,
                (Section::Aft, LastSegment::FreePod | LastSegment::Own(_)) => 1,
            };
            (0..self.segments(section).len() + last).flat_map(move |index| {
                let slot = SegmentSlot { section, index };
                let flanks = match self.own_segment(slot) {
                    Some(OwnSegment::Frame { .. }) => [Flank::Left, Flank::Right].map(Some),
                    Some(OwnSegment::CargoPod(_)) | None => [None; 2],
                };
                let engines = flanks.into_iter().flatten();
                [ShipSlot::Segment(slot)]
                    .into_iter()
                    .chain(engines.map(move |flank| ShipSlot::FlankEngine(slot, flank)))
            })
        };
        let spine = self.spine();
        let has_room = spine.segment_count() < spine.core.max_segments();
        let new_segment = |section| has_room.then_some(ShipSlot::NewSegment(section));
        let mut slots = vec![ShipSlot::Bow, ShipSlot::BowJets];
        slots.extend(segments(Section::Fore));
        slots.extend(new_segment(Section::Fore));
        slots.extend([ShipSlot::Core, ShipSlot::Weapon]);
        slots.extend(new_segment(Section::Aft));
        slots.extend(segments(Section::Aft));
        slots.extend([ShipSlot::Stern, ShipSlot::SternJets, ShipSlot::SternEngine]);
        slots
    }

    /// What is in `slot`; `None` if it is empty, which only flanks and places for new segments
    /// can be.
    pub(super) fn fitted_in(&self, slot: ShipSlot) -> Option<Fitted> {
        let own_parts = &self.own_parts;
        let engine = |engine: OwnPart<Engine>| {
            Thing::of_module(Module::Engine(engine.kind), engine.condition)
        };
        let jets = |jets: OwnPart<_>| Thing::of_module(Module::Jets(jets.kind), jets.condition);
        let own = match slot {
            ShipSlot::Weapon => self.own_weapon.map(Thing::Weapon),
            ShipSlot::Bow => own_parts.bow.map(|bow| Thing::Module(Module::Bow(bow))),
            ShipSlot::BowJets => own_parts.bow_jets.map(jets),
            ShipSlot::Segment(segment) => self.own_segment(segment).map(segment_thing),
            ShipSlot::FlankEngine(segment, flank) => match self.own_segment(segment)? {
                OwnSegment::Frame { left, right } => match flank {
                    Flank::Left => left.map(engine),
                    Flank::Right => right.map(engine),
                },
                OwnSegment::CargoPod(_) => None,
            },
            ShipSlot::NewSegment(_) => None,
            ShipSlot::Core => own_parts.core.map(|core| Thing::Module(Module::Core(core))),
            ShipSlot::Stern => own_parts
                .has_own_stern
                .then_some(Thing::Module(Module::Stern)),
            ShipSlot::SternEngine => own_parts.stern_engine.map(engine),
            ShipSlot::SternJets => own_parts.stern_jets.map(jets),
        };
        own.map(Fitted::Own)
            .or_else(|| match (slot, own_parts.last_segment) {
                (ShipSlot::NewSegment(_), _) => None,
                (ShipSlot::Segment(segment), LastSegment::LeftOff) if self.is_last(segment) => None,
                _ => self.free_thing(slot).map(Fitted::Free),
            })
    }

    pub(super) fn thing_in(&self, slot: ShipSlot) -> Option<Thing> {
        self.fitted_in(slot).map(Fitted::thing)
    }

    /// What of the free ship `slot` has or can have: its part or cannon there, and where a
    /// segment goes in aft its pod, while that is left off.
    fn free_thing(&self, slot: ShipSlot) -> Option<Thing> {
        const POD: Thing = Thing::Module(Module::CargoPod);
        let free = Fitting::default().spine().clone();
        let module = match slot {
            ShipSlot::Weapon => return Some(Thing::Weapon(Loadout::FREE_WEAPON)),
            ShipSlot::Segment(segment) => return self.is_last(segment).then_some(POD),
            ShipSlot::NewSegment(Section::Aft) => {
                return (self.own_parts.last_segment == LastSegment::LeftOff).then_some(POD);
            }
            ShipSlot::NewSegment(Section::Fore) | ShipSlot::FlankEngine(..) => return None,
            ShipSlot::Bow => Module::Bow(free.bow),
            ShipSlot::BowJets => Module::Jets(free.bow_jets),
            ShipSlot::Core => Module::Core(free.core),
            ShipSlot::Stern => Module::Stern,
            ShipSlot::SternEngine => Module::Engine(free.stern.engine?),
            ShipSlot::SternJets => Module::Jets(free.stern.jets),
        };
        Some(Thing::Module(module))
    }

    /// The free part that can be put back into `slot`; `None` if it is there or there is none.
    pub(super) fn missing_free_thing(&self, slot: ShipSlot) -> Option<Thing> {
        let free = self.free_thing(slot)?;
        match self.fitted_in(slot) {
            Some(Fitted::Free(_)) => None,
            Some(Fitted::Own(_)) | None => Some(free),
        }
    }

    /// The draft with the free part back in `slot` ([`Self::missing_free_thing`]), and the slot
    /// it is in then.
    pub(super) fn with_free_thing(&self, slot: ShipSlot) -> Option<(Self, ShipSlot)> {
        self.missing_free_thing(slot)?;
        match slot {
            ShipSlot::NewSegment(_) => {
                let mut draft = self.clone();
                draft.own_parts.last_segment = LastSegment::FreePod;
                let last = SegmentSlot {
                    section: Section::Aft,
                    index: draft.own_parts.aft.len(),
                };
                Some((draft, ShipSlot::Segment(last)))
            }
            ShipSlot::Weapon
            | ShipSlot::Bow
            | ShipSlot::BowJets
            | ShipSlot::Segment(_)
            | ShipSlot::FlankEngine(..)
            | ShipSlot::Core
            | ShipSlot::Stern
            | ShipSlot::SternEngine
            | ShipSlot::SternJets => self.taken_off(slot),
        }
    }

    /// Whether `slot` can go without anything: a flank, a segment of the player's own, and the
    /// free pod, for a lighter ship.
    pub(super) fn can_be_empty(&self, slot: ShipSlot) -> bool {
        self.taken_off(slot).is_some() && self.missing_free_thing(slot).is_none()
    }

    /// The draft with `thing` in `slot`, and the slot it is in then (a new segment gets one of
    /// its own); what was there is spare again. `None` if it doesn't fit there, or if the free
    /// ship has the same there: that would only put it at risk.
    pub(super) fn fitted(&self, slot: ShipSlot, thing: Thing) -> Option<(Self, ShipSlot)> {
        let same_as_free = self.free_thing(slot).is_some_and(|free| {
            // An own pod beside the free one makes a longer ship.
            let is_new = matches!(slot, ShipSlot::NewSegment(_));
            // Damaged or not.
            let whole = |thing: Thing| match thing {
                Thing::DamagedPart(part) => Thing::Module(part.module),
                Thing::Substance(_)
                | Thing::Item(_)
                | Thing::Weapon(_)
                | Thing::Module(_)
                | Thing::Valuable(_)
                | Thing::Material(_) => thing,
            };
            !is_new && whole(thing) == free
        });
        if same_as_free {
            return None;
        }
        self.with_own(slot, thing)
    }

    /// The draft with `thing` in `slot`, whatever the free ship has there.
    fn with_own(&self, slot: ShipSlot, thing: Thing) -> Option<(Self, ShipSlot)> {
        let mut draft = self.clone();
        let (module, condition) = match (slot, thing) {
            (ShipSlot::Weapon, Thing::Weapon(kind)) => {
                draft.own_weapon = Some(kind);
                return Some((draft, slot));
            }
            (_, thing) => thing.as_module()?,
        };
        let own_parts = &mut draft.own_parts;
        match (slot, module) {
            (ShipSlot::Bow, Module::Bow(bow)) => own_parts.bow = Some(bow),
            (ShipSlot::BowJets, Module::Jets(kind)) => {
                own_parts.bow_jets = Some(OwnPart { kind, condition });
            }
            (ShipSlot::SternJets, Module::Jets(kind)) => {
                own_parts.stern_jets = Some(OwnPart { kind, condition });
            }
            (ShipSlot::Core, Module::Core(core)) => own_parts.core = Some(core),
            (ShipSlot::Stern, Module::Stern) => own_parts.has_own_stern = true,
            (ShipSlot::SternEngine, Module::Engine(kind)) => {
                own_parts.stern_engine = Some(OwnPart { kind, condition });
            }
            (ShipSlot::FlankEngine(segment, flank), Module::Engine(kind)) => {
                *draft.flank_mut(segment, flank)? = Some(OwnPart { kind, condition });
            }
            (ShipSlot::Segment(segment), module) => {
                let new = new_segment(module, condition)?;
                match (draft.own_segment_mut(segment), new) {
                    // A frame for a frame keeps the engines on its flanks.
                    (Some(OwnSegment::Frame { .. }), OwnSegment::Frame { .. }) => {}
                    (Some(old), new) => *old = new,
                    (None, new) if self.is_last(segment) => {
                        draft.own_parts.last_segment = LastSegment::Own(new);
                    }
                    (None, _) => return None,
                }
            }
            (ShipSlot::NewSegment(section), module) => {
                let new = new_segment(module, condition)?;
                // Next to the core.
                let index = match section {
                    Section::Fore => draft.own_parts.fore.len(),
                    Section::Aft => 0,
                };
                draft.segments_mut(section).insert(index, new);
                return Some((draft, ShipSlot::Segment(SegmentSlot { section, index })));
            }
            (
                ShipSlot::Weapon
                | ShipSlot::Bow
                | ShipSlot::BowJets
                | ShipSlot::FlankEngine(..)
                | ShipSlot::Core
                | ShipSlot::Stern
                | ShipSlot::SternEngine
                | ShipSlot::SternJets,
                Module::Bow(_)
                | Module::Core(_)
                | Module::Frame
                | Module::CargoPod
                | Module::Stern
                | Module::Engine(_)
                | Module::Jets(_),
            ) => return None,
        }
        Some((draft, slot))
    }

    /// Where an engine goes on `flank` of a frame.
    fn flank_mut(
        &mut self,
        segment: SegmentSlot,
        flank: Flank,
    ) -> Option<&mut Option<OwnPart<Engine>>> {
        match self.own_segment_mut(segment)? {
            OwnSegment::Frame { left, right } => Some(match flank {
                Flank::Left => left,
                Flank::Right => right,
            }),
            OwnSegment::CargoPod(_) => None,
        }
    }

    /// The draft without the own thing in `slot`, or without the free pod, and the slot at its
    /// place then. The free ship's part takes the place of the own one; a segment goes with
    /// the engines on it. `None` if there is nothing to take off.
    pub(super) fn taken_off(&self, slot: ShipSlot) -> Option<(Self, ShipSlot)> {
        let is_free_pod = matches!(slot, ShipSlot::Segment(_));
        match self.fitted_in(slot)? {
            Fitted::Free(_) if !is_free_pod => return None,
            Fitted::Free(_) | Fitted::Own(_) => {}
        }
        let mut draft = self.clone();
        let own_parts = &mut draft.own_parts;
        match slot {
            ShipSlot::Weapon => draft.own_weapon = None,
            ShipSlot::Bow => own_parts.bow = None,
            ShipSlot::BowJets => own_parts.bow_jets = None,
            ShipSlot::Segment(segment) if self.is_last(segment) => {
                own_parts.last_segment = match own_parts.last_segment {
                    LastSegment::Own(_) => LastSegment::FreePod,
                    LastSegment::FreePod | LastSegment::LeftOff => LastSegment::LeftOff,
                };
            }
            ShipSlot::Segment(SegmentSlot { section, index }) => {
                draft.segments_mut(section).remove(index);
            }
            ShipSlot::FlankEngine(segment, flank) => *draft.flank_mut(segment, flank)? = None,
            ShipSlot::NewSegment(_) => return None,
            ShipSlot::Core => own_parts.core = None,
            ShipSlot::Stern => own_parts.has_own_stern = false,
            ShipSlot::SternEngine => own_parts.stern_engine = None,
            ShipSlot::SternJets => own_parts.stern_jets = None,
        }
        let slot = match slot {
            // The next one moved up, if there is one.
            ShipSlot::Segment(SegmentSlot { section, .. }) if !draft.slots().contains(&slot) => {
                ShipSlot::NewSegment(section)
            }
            slot => slot,
        };
        Some((draft, slot))
    }

    pub(super) fn takes(&self, slot: ShipSlot, thing: Thing) -> bool {
        self.fitted(slot, thing).is_some()
    }

    /// Where `thing` most likely goes: a slot without an own part if there is one, the stern
    /// before the flanks, and new segments behind the core.
    pub(super) fn best_slot(&self, thing: Thing) -> Option<ShipSlot> {
        self.slots()
            .into_iter()
            .filter(|&slot| self.takes(slot, thing))
            .min_by_key(|&slot| {
                let preferred = matches!(
                    slot,
                    ShipSlot::SternEngine | ShipSlot::NewSegment(Section::Aft)
                );
                let is_own = matches!(self.fitted_in(slot), Some(Fitted::Own(_)));
                (is_own, !preferred)
            })
    }

    /// What it takes out of the stash.
    pub(super) fn gear(&self) -> Gear {
        let mut gear = self.carried.clone();
        gear.weapons.extend(self.own_weapon);
        gear.append(self.own_parts.gear());
        gear
    }

    /// What the hold takes, on the free ship: a loadout that can always fly.
    pub(super) fn with_free_ship(&self) -> Loadout {
        Loadout {
            carried: self.carried.clone(),
            ..Loadout::default()
        }
    }

    /// How many of `thing` are left in `stash` besides what the ship and its hold take.
    pub(super) fn spare_count(&self, stash: &Stash, thing: Thing) -> u32 {
        stash
            .count(thing)
            .saturating_sub(self.gear().count_of(thing))
    }

    /// What the ship's parts give it in the condition they are in.
    pub(super) fn output(&self, modules: &ModuleConfig) -> ShipOutput {
        let stats = ShipStats::of_spine(&self.spine(), modules);
        let conditions = PartConditions::of_fitted(&stats, &self.conditions());
        stats.output(&conditions, modules)
    }

    pub(super) fn hold_capacity_grams(&self, modules: &ModuleConfig) -> u32 {
        self.output(modules).hold_capacity_grams
    }

    /// The draft with a step more of `thing` in the hold ([`step_count`]), as far as `stash`
    /// can spare it and there is room; `None` if there is none of either. Modules only go on
    /// the ship, and valuables and materials are of no use in a match.
    pub(super) fn with_carried(
        &self,
        thing: Thing,
        stash: &Stash,
        hold_config: &HoldConfig,
        modules: &ModuleConfig,
    ) -> Option<Self> {
        match thing {
            Thing::Substance(_) | Thing::Item(_) | Thing::Weapon(_) => {}
            Thing::Module(_) | Thing::DamagedPart(_) | Thing::Valuable(_) | Thing::Material(_) => {
                return None;
            }
        }
        let free_grams = self
            .hold_capacity_grams(modules)
            .saturating_sub(hold_config.gear_grams(&self.carried));
        let count = step_count(thing)
            .min(self.spare_count(stash, thing))
            .min(free_grams / hold_config.grams(thing).max(1));
        if count == 0 {
            return None;
        }
        let mut draft = self.clone();
        draft.carried.add(thing, count);
        Some(draft)
    }

    /// The draft with a step less of `thing` in the hold ([`step_count`]).
    pub(super) fn without_carried(&self, thing: Thing) -> Self {
        let mut draft = self.clone();
        draft.carried.take(thing, step_count(thing));
        draft
    }

    /// What the hold takes in but has no room for, after a change to the ship made it smaller.
    pub(super) fn overflow(&self, hold_config: &HoldConfig, modules: &ModuleConfig) -> Gear {
        let mut free_grams = self.hold_capacity_grams(modules);
        let mut overflow = Gear::default();
        for (thing, count) in self.carried.entries() {
            let grams = hold_config.grams(thing);
            let fitting = count.min(free_grams / grams.max(1));
            free_grams -= grams * fitting;
            overflow.add(thing, count - fitting);
        }
        overflow
    }

    /// Whether a frame has unlike engines on its flanks, so that thrust turns the ship.
    pub(super) fn is_lopsided(&self) -> bool {
        let spine = self.spine();
        spine
            .fore
            .iter()
            .chain(&spine.aft)
            .any(|segment| match segment {
                Segment::Frame { left, right } => left != right,
                Segment::CargoPod => false,
            })
    }

    /// The loadout it makes, or all that keeps it from flying.
    pub(super) fn loadout(
        &self,
        hold_config: &HoldConfig,
        modules: &ModuleConfig,
    ) -> Result<Loadout, Vec<DraftProblem>> {
        let fitting = LoadoutFitting::new(self.own_parts.clone());
        let mut problems = Vec::new();
        match fitting {
            Ok(_) => {}
            Err(FittingError::OverPowerBudget { draw, budget }) => {
                problems.push(DraftProblem::OverPowerBudget { draw, budget });
            }
            Err(FittingError::TooLong { segments, max }) => {
                problems.push(DraftProblem::TooLong { segments, max });
            }
            Err(FittingError::NoEngine) => unreachable!("the free ship's is there"),
        }
        if !self.overflow(hold_config, modules).is_empty() {
            problems.push(DraftProblem::HoldTooSmall);
        }
        match fitting {
            Ok(fitting) if problems.is_empty() => Ok(Loadout {
                fitting,
                own_weapon: self.own_weapon,
                carried: self.carried.clone(),
            }),
            Ok(_) | Err(_) => Err(problems),
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use kyper_sim::fitting::{Bow, Core, Jets};

    use super::*;

    pub(in super::super) const KIT: Thing = Thing::Item(ItemKind::RepairKit);
    const CANNON: Thing = Thing::Weapon(WeaponKind::Cannon);
    const LAUNCHER: Thing = Thing::Weapon(WeaponKind::GrenadeLauncher);
    const FRAME: Thing = Thing::Module(Module::Frame);
    const RAM: Thing = Thing::Module(Module::Bow(Bow::Ram));
    const DOUBLE: Thing = Thing::Module(Module::Engine(Engine::Double));
    const POD: Thing = Thing::Module(Module::CargoPod);
    const LARGE: Thing = Thing::Module(Module::Engine(Engine::Large));
    const VECTORED: Thing = Thing::Module(Module::Engine(Engine::Vectored));

    fn configs() -> (HoldConfig, ModuleConfig) {
        (HoldConfig::default(), ModuleConfig::default())
    }

    fn stash_with(things: &[Thing]) -> Stash {
        let mut gear = Gear::default();
        for &thing in things {
            gear.push(thing);
        }
        let mut stash = Stash::default();
        stash.put(&gear);
        stash
    }

    fn owned(stock: StockFitting) -> Loadout {
        Loadout {
            fitting: LoadoutFitting::whole(&stock.fitting()),
            ..default()
        }
    }

    /// The draft of a loadout on own modules, and a stash that holds just that.
    fn own_draft(stock: StockFitting) -> (LoadoutDraft, Stash) {
        let loadout = owned(stock);
        let mut stash = Stash::default();
        stash.put(&loadout.gear());
        (LoadoutDraft::of(&loadout), stash)
    }

    /// Free parts and the free cannon, and nothing in the hold.
    pub(in super::super) fn free_draft() -> LoadoutDraft {
        LoadoutDraft::of(&Loadout::default())
    }

    fn loadout(draft: &LoadoutDraft) -> Result<Loadout, Vec<DraftProblem>> {
        let (hold_config, modules) = configs();
        draft.loadout(&hold_config, &modules)
    }

    fn segment(section: Section, index: usize) -> SegmentSlot {
        SegmentSlot { section, index }
    }

    fn put(draft: &LoadoutDraft, slot: ShipSlot, thing: Thing) -> LoadoutDraft {
        draft.fitted(slot, thing).expect("the slot takes it").0
    }

    #[test]
    fn a_loadout_and_its_draft_are_the_same() {
        let mut launcher = Loadout {
            own_weapon: Some(WeaponKind::GrenadeLauncher),
            ..default()
        };
        launcher.carried.push(KIT);
        for picked in [
            Loadout::default(),
            launcher,
            owned(StockFitting::Light),
            owned(StockFitting::Heavy),
        ] {
            let draft = LoadoutDraft::of(&picked);
            assert_eq!(loadout(&draft), Ok(picked.clone()));
            let mut gear: Vec<Thing> = draft.gear().entries().map(|(thing, _)| thing).collect();
            let mut taken: Vec<Thing> = picked.gear().entries().map(|(thing, _)| thing).collect();
            gear.sort_by_key(|thing| format!("{thing:?}"));
            taken.sort_by_key(|thing| format!("{thing:?}"));
            assert_eq!(gear, taken);
        }
    }

    /// Ten at a time, and what is left of the stack or fits at the end.
    #[test]
    fn substances_move_by_the_ten() {
        const COMMON: Thing = Thing::Substance(SubstanceKind::Brack);
        let (hold_config, modules) = configs();
        let stash_of = |count| {
            let mut substances = Gear::default();
            substances.add(COMMON, count);
            let mut stash = Stash::default();
            stash.put(&substances);
            stash
        };
        let few = stash_of(25);
        let mut draft = LoadoutDraft::of(&Loadout::default());
        for taken in [10, 20, 25] {
            draft = draft
                .with_carried(COMMON, &few, &hold_config, &modules)
                .expect("there are some left");
            assert_eq!(draft.carried.count_of(COMMON), taken);
        }
        let more = draft.with_carried(COMMON, &few, &hold_config, &modules);
        assert_eq!(more, None);
        draft = draft.without_carried(COMMON);
        assert_eq!(draft.carried.count_of(COMMON), 15);

        let many = stash_of(1000);
        while let Some(more) = draft.with_carried(COMMON, &many, &hold_config, &modules) {
            draft = more;
        }
        let room = draft.hold_capacity_grams(&modules) - hold_config.gear_grams(&draft.carried);
        assert!(room < hold_config.grams(COMMON), "full");
        assert!(loadout(&draft).is_ok());
    }

    /// Part by part on the free ship, which flies all along.
    #[test]
    fn own_parts_replace_free_ones_slot_by_slot() {
        let things = [RAM, DOUBLE, FRAME, LARGE, LAUNCHER];
        let stash = stash_with(&things);
        let mut draft = free_draft();
        assert_eq!(draft.gear(), Gear::default());
        for (index, thing) in things.into_iter().enumerate() {
            let slot = draft.best_slot(thing).expect("a slot takes it");
            let before = draft.fitted_in(slot);
            assert!(!matches!(before, Some(Fitted::Own(_))), "{thing:?}");
            let (fitted, slot) = draft.fitted(slot, thing).unwrap();
            draft = fitted;
            assert_eq!(draft.fitted_in(slot), Some(Fitted::Own(thing)));
            assert_eq!(draft.spare_count(&stash, thing), 0);
            let taken: u32 = draft.gear().entries().map(|(_, count)| count).sum();
            assert_eq!(taken as usize, index + 1, "nothing but own things");
            assert!(loadout(&draft).is_ok());
        }
        assert_eq!(draft.held_by(&stash), draft);
        assert_eq!(draft.all_free(), free_draft());
        assert_eq!(draft.held_by(&Stash::default()), free_draft());
    }

    #[test]
    fn what_was_in_the_slot_goes_back_to_the_stash() {
        let stash = stash_with(&[DOUBLE, VECTORED]);
        let draft = put(&free_draft(), ShipSlot::SternEngine, DOUBLE);
        let draft = put(&draft, ShipSlot::SternEngine, VECTORED);
        assert_eq!(draft.spare_count(&stash, DOUBLE), 1);
        assert_eq!(draft.spare_count(&stash, VECTORED), 0);

        let (draft, _) = draft.taken_off(ShipSlot::SternEngine).unwrap();
        assert_eq!(draft.spare_count(&stash, VECTORED), 1);
        assert_eq!(draft, free_draft(), "the free engine is back");
        assert_eq!(
            draft.fitted_in(ShipSlot::SternEngine),
            Some(Fitted::Free(LARGE))
        );
    }

    /// It would fly no better, and could be lost.
    #[test]
    fn a_slot_takes_no_part_like_its_free_one() {
        let free = free_draft();
        let last = ShipSlot::Segment(segment(Section::Aft, 0));
        for slot in free.slots() {
            let Some(thing) = free.thing_in(slot) else {
                continue;
            };
            assert!(!free.takes(slot, thing), "{slot:?}");
            if slot != last {
                assert_eq!(free.taken_off(slot), None, "{slot:?} is never empty");
            }
        }
        let worn = Thing::DamagedPart(worn_engine());
        assert!(!free.takes(ShipSlot::SternEngine, worn));
        assert!(free.takes(ShipSlot::NewSegment(Section::Aft), POD));
        let framed = put(&free, last, FRAME);
        let flank = ShipSlot::FlankEngine(segment(Section::Aft, 0), Flank::Left);
        assert!(framed.takes(flank, LARGE), "no free engine there");
    }

    /// For a ship as light as can be; there is only ever one free pod.
    #[test]
    fn the_free_pod_comes_off_and_back() {
        let last = ShipSlot::Segment(segment(Section::Aft, 0));
        let new_aft = ShipSlot::NewSegment(Section::Aft);
        let free = free_draft();
        assert!(free.can_be_empty(last));
        assert_eq!(free.missing_free_thing(last), None);
        assert_eq!(free.missing_free_thing(new_aft), None);
        let (light, slot) = free.taken_off(last).unwrap();
        assert_eq!(slot, new_aft);
        assert_eq!(&light.spine(), StockFitting::Light.fitting().spine());
        assert!(light.gear().is_empty());
        let picked = loadout(&light).unwrap();
        assert_eq!(LoadoutDraft::of(&picked), light);
        assert_eq!(light.missing_free_thing(new_aft), Some(POD));
        assert_eq!(light.with_free_thing(new_aft), Some((free.clone(), last)));

        // A frame in its place, and the pod again.
        let framed = put(&free, last, FRAME);
        assert_eq!(framed.spine().segment_count(), 1);
        assert_eq!(framed.missing_free_thing(last), Some(POD));
        assert_eq!(framed.taken_off(last), Some((free.clone(), last)));
        assert_eq!(framed.with_free_thing(last), Some((free, last)));
    }

    fn stash_gear(things: &[Thing]) -> Gear {
        let mut gear = Gear::default();
        for &thing in things {
            gear.push(thing);
        }
        gear
    }

    #[test]
    fn segments_go_in_next_to_the_core_and_come_out_with_their_engines() {
        let new_aft = ShipSlot::NewSegment(Section::Aft);
        let first = segment(Section::Aft, 0);
        let (light, _) = own_draft(StockFitting::Light);
        let (framed, slot) = light.fitted(new_aft, FRAME).unwrap();
        assert_eq!(slot, ShipSlot::Segment(first));
        let left = ShipSlot::FlankEngine(first, Flank::Left);
        let engined = put(&framed, left, LARGE);
        assert!(engined.is_lopsided());
        assert!(loadout(&engined).is_ok(), "one engine alone is fine");
        assert_eq!(
            put(&engined, slot, FRAME),
            engined,
            "a frame for a frame keeps the engine"
        );

        let podded = put(&engined, new_aft, POD);
        assert_eq!(podded.thing_in(slot), Some(POD));
        let (without_pod, next) = podded.taken_off(slot).unwrap();
        assert_eq!(without_pod, engined);
        assert_eq!(next, slot, "the frame moved up");
        assert_eq!(engined.taken_off(slot), Some((light, new_aft)));
        let replaced = put(&engined, slot, POD);
        assert_eq!(replaced.gear().count_of(LARGE), 1, "only the stern's");
    }

    #[test]
    fn there_is_a_place_for_a_new_segment_while_the_core_allows_one() {
        let places = |stock| {
            let (draft, _) = own_draft(stock);
            let slots = draft.slots();
            let is_place = |slot: &&ShipSlot| matches!(slot, ShipSlot::NewSegment(_));
            slots.iter().filter(is_place).count()
        };
        assert_eq!(places(StockFitting::Light), 2);
        assert_eq!(places(StockFitting::Heavy), 0, "four segments");
    }

    /// The thing goes where it fits and nowhere else.
    #[test]
    fn slots_take_their_kind_only() {
        let (heavy, _) = own_draft(StockFitting::Heavy);
        let takers = |thing: Thing| {
            let slots = heavy.slots().into_iter();
            slots.filter(|&slot| heavy.takes(slot, thing)).count()
        };
        assert_eq!(takers(LAUNCHER), 1);
        assert_eq!(takers(CANNON), 0, "every ship has one");
        assert_eq!(takers(DOUBLE), 5);
        assert_eq!(takers(LARGE), 4, "the flanks");
        assert_eq!(takers(FRAME), 4);
        assert_eq!(takers(Thing::Module(Module::Jets(Jets::Strong))), 2);
        assert_eq!(takers(Thing::Module(Module::Stern)), 0);
        assert_eq!(takers(KIT), 0);
    }

    #[test]
    fn a_weapon_replaces_the_free_cannon() {
        let stash = stash_with(&[LAUNCHER, CANNON]);
        let free = free_draft();
        assert_eq!(free.fitted_in(ShipSlot::Weapon), Some(Fitted::Free(CANNON)));
        assert_eq!(free.spare_count(&stash, CANNON), 1);

        let armed = put(&free, ShipSlot::Weapon, LAUNCHER);
        assert_eq!(armed.spare_count(&stash, LAUNCHER), 0);
        assert_eq!(
            loadout(&armed).unwrap().own_weapon,
            Some(WeaponKind::GrenadeLauncher)
        );
        assert_eq!(armed.taken_off(ShipSlot::Weapon).unwrap().0, free);
        assert_eq!(armed.held_by(&Stash::default()), free, "launcher gone");
    }

    #[test]
    fn the_hold_takes_what_the_stash_has_to_spare() {
        let (hold_config, modules) = configs();
        let stash = stash_with(&[KIT, KIT, POD]);
        let mut draft = LoadoutDraft::of(&Loadout::default());
        let take =
            |draft: &LoadoutDraft, thing| draft.with_carried(thing, &stash, &hold_config, &modules);
        for left in [1, 0] {
            draft = take(&draft, KIT).expect("a spare one");
            assert_eq!(draft.spare_count(&stash, KIT), left);
        }
        assert_eq!(take(&draft, KIT), None, "none left");
        assert_eq!(take(&draft, POD), None, "modules go on the ship");
        draft = draft.without_carried(KIT);
        assert_eq!(draft.spare_count(&stash, KIT), 1);
        assert_eq!(draft.carried.count_of(KIT), 1);
    }

    /// A smaller hold keeps what it has no room for, and the ship waits.
    #[test]
    fn a_hold_that_got_too_small_says_so() {
        let (hold_config, modules) = configs();
        let (mut draft, mut stash) = own_draft(StockFitting::Medium);
        stash.put(&stash_gear(&[KIT; 1000]));
        while let Some(more) = draft.with_carried(KIT, &stash, &hold_config, &modules) {
            draft = more;
        }
        assert!(loadout(&draft).is_ok(), "full, not too full");
        let taken = draft.carried.count_of(KIT);

        let pod = ShipSlot::Segment(segment(Section::Aft, 0));
        // Without the own pod, and the free one after it.
        let (free_pod, _) = draft.taken_off(pod).unwrap();
        assert!(loadout(&free_pod).is_ok());
        let (smaller, _) = free_pod.taken_off(pod).unwrap();
        assert_eq!(smaller.carried.count_of(KIT), taken, "nothing dropped");
        let overflow = smaller.overflow(&hold_config, &modules).count_of(KIT);
        assert!(overflow > 0 && overflow < taken);
        assert_eq!(loadout(&smaller), Err(vec![DraftProblem::HoldTooSmall]));
        let packed = (0..overflow).fold(smaller, |draft, _| draft.without_carried(KIT));
        assert!(loadout(&packed).is_ok());
    }

    #[test]
    fn too_much_power_is_the_cores_problem() {
        let (mut draft, _) = own_draft(StockFitting::Heavy);
        for flank in [Flank::Left, Flank::Right] {
            let slot = ShipSlot::FlankEngine(segment(Section::Fore, 0), flank);
            draft = put(&draft, slot, VECTORED);
        }
        let problems = loadout(&draft).unwrap_err();
        let (draw, budget) = (12, 9);
        assert_eq!(problems, [DraftProblem::OverPowerBudget { draw, budget }]);
        assert_eq!(problems[0].slot(), Some(ShipSlot::Core));
        let core = Thing::Module(Module::Core(Core::Large));
        assert!(loadout(&put(&draft, ShipSlot::Core, core)).is_ok());
        let (free_core, _) = draft.taken_off(ShipSlot::Core).unwrap();
        assert_eq!(loadout(&free_core), Err(problems));
    }

    /// The light ship with its engine at 60 %, and a stash that holds just that.
    fn worn_draft() -> (LoadoutDraft, Stash) {
        let loadout = Loadout {
            fitting: LoadoutFitting::all_own(
                &StockFitting::Light.fitting(),
                &FittedConditions::new([ConditionPercent::new(60)]),
            ),
            ..default()
        };
        let mut stash = Stash::default();
        stash.put(&loadout.gear());
        (LoadoutDraft::of(&loadout), stash)
    }

    fn worn_engine() -> DamagedPart {
        DamagedPart {
            module: Module::Engine(Engine::Large),
            condition: ConditionPercent::new(60),
        }
    }

    #[test]
    fn a_damaged_part_flies_as_it_is_or_repaired() {
        let (draft, stash) = worn_draft();
        assert_eq!(draft.held_by(&stash), draft);
        assert_eq!(draft.damaged_parts(), [worn_engine()]);
        let picked = loadout(&draft).unwrap();
        assert_eq!(picked.gear().damaged_parts, [worn_engine()]);
        assert_eq!(LoadoutDraft::of(&picked), draft);

        let whole = own_draft(StockFitting::Light).0;
        assert_eq!(draft.repaired(ShipSlot::SternEngine), whole);
        assert_eq!(draft.repaired(ShipSlot::Bow), draft, "nothing to repair");
        let (_, modules) = configs();
        let forward = |draft: &LoadoutDraft| draft.output(&modules).forward.force;
        assert!(forward(&draft) < forward(&whole));
    }

    /// A whole part fills the slot of a damaged or broken one, but a damaged one is never put on
    /// unasked: the free one takes its place.
    #[test]
    fn a_slot_takes_a_whole_spare_but_no_damaged_one() {
        let (worn, _) = worn_draft();
        let (whole, mut stash) = own_draft(StockFitting::Light);
        assert_eq!(worn.held_by(&stash), whole);

        assert_eq!(stash.take(&stash_gear(&[LARGE])), Ok(()));
        let damaged = Thing::DamagedPart(worn_engine());
        stash.put(&stash_gear(&[damaged]));
        let held = whole.held_by(&stash);
        assert_eq!(
            held.fitted_in(ShipSlot::SternEngine),
            Some(Fitted::Free(LARGE))
        );
        assert_eq!(held.spare_count(&stash, damaged), 1);
        assert!(loadout(&held).is_ok());
    }
}
