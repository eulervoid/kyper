//! What a player puts together on the LOADOUT tab (`docs/PLAN.md` §11.4, §11.8): a
//! [`LoadoutDraft`], the ship with its slots and the hold.
//!
//! A draft only holds what the stash has ([`LoadoutDraft::held_by`]), and what it holds is not
//! spare ([`LoadoutDraft::spare_count`]), so each thing is in one place: in the stash, in the
//! hold or on the ship. Unlike a [`Loadout`] it may be unfinished: an own ship starts with
//! empty slots, and may draw too much power or have too small a hold for a while. The
//! [`DraftProblem`]s say what is left to do. Whenever a draft can fly, it becomes the profile's
//! loadout ([`LoadoutDrafts::set`]), so the profile keeps the last one that did; Launch and
//! Ready wait for every draft to fly.
//!
//! A slot remembers the condition of its part. Once the stash has none like it any more (it broke
//! in the match, or was repaired) a whole one takes its place if there is one, as in
//! `Stash::fit`, and otherwise the slot is empty.

use std::collections::BTreeMap;

use bevy::prelude::*;
use kyper_net::protocol::ProfileRequest;
use kyper_profile::{Stash, repair_cost};
use kyper_sim::fitting::{Bow, Core, Engine, FittingError, Jets, Segment, Spine, Stern};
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
            profiles.change(player, [ProfileRequest::SetLoadout(loadout)]);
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
        let set_loadout = loadout.ok().map(ProfileRequest::SetLoadout);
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

/// Which ship a player flies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ShipChoice {
    Free,
    Own,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct LoadoutDraft {
    pub(super) ship: ShipChoice,
    /// A weapon out of the stash on the free ship; it flies with its own cannon without one.
    free_ship_weapon: Option<WeaponKind>,
    /// Kept while the free ship is picked, when its parts are spare and may go elsewhere.
    own_ship: OwnShip,
    /// What the hold takes in.
    pub(super) carried: Gear,
}

/// A ship built from the player's own modules, with slots that may be empty.
#[derive(Debug, Clone, PartialEq)]
struct OwnShip {
    weapon: Option<WeaponKind>,
    bow: Option<Bow>,
    bow_jets: Option<DraftPart<Jets>>,
    /// Between the bow and the core, front to back.
    fore: Vec<DraftSegment>,
    core: Option<Core>,
    /// Between the core and the stern, front to back.
    aft: Vec<DraftSegment>,
    has_stern: bool,
    stern_engine: Option<DraftPart<Engine>>,
    stern_jets: Option<DraftPart<Jets>>,
}

/// An engine or a pair of jets, and its condition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DraftPart<Kind> {
    kind: Kind,
    condition: ConditionPercent,
}

/// A [`Segment`] with the condition of its parts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DraftSegment {
    Frame {
        left: Option<DraftPart<Engine>>,
        right: Option<DraftPart<Engine>>,
    },
    CargoPod(ConditionPercent),
}

impl DraftSegment {
    fn segment(self) -> Segment {
        match self {
            DraftSegment::Frame { left, right } => Segment::Frame {
                left: left.map(|engine| engine.kind),
                right: right.map(|engine| engine.kind),
            },
            DraftSegment::CargoPod(_) => Segment::CargoPod,
        }
    }

    fn thing(self) -> Thing {
        match self {
            DraftSegment::Frame { .. } => Thing::Module(Module::Frame),
            DraftSegment::CargoPod(condition) => Thing::of_module(Module::CargoPod, condition),
        }
    }
}

/// Between the bow and the core, or between the core and the stern.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Section {
    Fore,
    Aft,
}

/// A segment, by its section and its index there, front to back.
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
    /// A frame segment or cargo pod. Emptying it takes it out of the ship.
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
    /// Nothing in a slot the ship can't do without. (Of the engine slots it is the stern's, but
    /// any engine does.)
    Empty(ShipSlot),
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
            DraftProblem::Empty(slot) => Some(slot),
            DraftProblem::OverPowerBudget { .. } | DraftProblem::TooLong { .. } => {
                Some(ShipSlot::Core)
            }
            DraftProblem::HoldTooSmall => None,
        }
    }
}

impl Section {
    /// Where a new segment goes: next to the core.
    fn new_index(self, ship: &OwnShip) -> usize {
        match self {
            Section::Fore => ship.fore.len(),
            Section::Aft => 0,
        }
    }
}

impl OwnShip {
    fn of(fitting: &LoadoutFitting, weapon: WeaponKind) -> Self {
        let conditions = fitting.conditions();
        // In the order of `Spine::breakable_modules`.
        let mut next_part = 0;
        let mut next_condition = || {
            next_part += 1;
            conditions.get(next_part - 1)
        };
        let fitting = fitting.fitting();
        let spine = fitting.spine();
        let engine = |engine: Option<Engine>, next: &mut dyn FnMut() -> ConditionPercent| {
            engine.map(|kind| DraftPart {
                kind,
                condition: next(),
            })
        };
        let [fore, aft] = [&spine.fore, &spine.aft].map(|segments| {
            segments
                .iter()
                .map(|segment| match *segment {
                    Segment::Frame { left, right } => DraftSegment::Frame {
                        left: engine(left, &mut next_condition),
                        right: engine(right, &mut next_condition),
                    },
                    Segment::CargoPod => DraftSegment::CargoPod(next_condition()),
                })
                .collect()
        });
        let stern_engine = engine(spine.stern.engine, &mut next_condition);
        let [bow_jets, stern_jets] = [spine.bow_jets, spine.stern.jets].map(|kind| DraftPart {
            kind,
            condition: next_condition(),
        });
        Self {
            weapon: Some(weapon),
            bow: Some(spine.bow),
            bow_jets: Some(bow_jets),
            fore,
            core: Some(spine.core),
            aft,
            has_stern: true,
            stern_engine,
            stern_jets: Some(stern_jets),
        }
    }

    /// The ship with basic parts in the empty slots, but no engine it lacks: what is drawn
    /// and what its stats are of. The ship itself if none is empty.
    fn spine(&self) -> Spine {
        let segments = |segments: &[DraftSegment]| {
            let segments = segments.iter().copied();
            segments.map(DraftSegment::segment).collect()
        };
        let jets = |jets: Option<DraftPart<Jets>>| jets.map(|jets| jets.kind).unwrap_or_default();
        Spine {
            bow: self.bow.unwrap_or_default(),
            bow_jets: jets(self.bow_jets),
            fore: segments(&self.fore),
            core: self.core.unwrap_or_default(),
            aft: segments(&self.aft),
            stern: Stern {
                engine: self.stern_engine.map(|engine| engine.kind),
                jets: jets(self.stern_jets),
            },
        }
    }

    /// The conditions of the parts of [`Self::spine`].
    fn conditions(&self) -> FittedConditions {
        let whole = ConditionPercent::WHOLE;
        let segments = self.fore.iter().chain(&self.aft);
        let segments = segments.flat_map(|segment| match *segment {
            DraftSegment::Frame { left, right } => {
                [left, right].map(|engine| engine.map(|engine| engine.condition))
            }
            DraftSegment::CargoPod(condition) => [Some(condition), None],
        });
        let engine = self.stern_engine.map(|engine| engine.condition);
        let jets = [self.bow_jets, self.stern_jets]
            .map(|jets| Some(jets.map_or(whole, |jets| jets.condition)));
        FittedConditions::new(segments.chain([engine]).chain(jets).flatten())
    }

    fn segments(&self, section: Section) -> &Vec<DraftSegment> {
        match section {
            Section::Fore => &self.fore,
            Section::Aft => &self.aft,
        }
    }

    fn segments_mut(&mut self, section: Section) -> &mut Vec<DraftSegment> {
        match section {
            Section::Fore => &mut self.fore,
            Section::Aft => &mut self.aft,
        }
    }

    fn flank_engine(&self, segment: SegmentSlot, flank: Flank) -> Option<DraftPart<Engine>> {
        match self.segments(segment.section).get(segment.index)? {
            DraftSegment::Frame { left, right } => match flank {
                Flank::Left => *left,
                Flank::Right => *right,
            },
            DraftSegment::CargoPod(_) => None,
        }
    }

    fn set_flank_engine(
        &mut self,
        segment: SegmentSlot,
        flank: Flank,
        engine: Option<DraftPart<Engine>>,
    ) {
        if let Some(DraftSegment::Frame { left, right }) =
            self.segments_mut(segment.section).get_mut(segment.index)
        {
            match flank {
                Flank::Left => *left = engine,
                Flank::Right => *right = engine,
            }
        }
    }

    /// Every slot, front to back; the jets and the weapon after what they sit on.
    fn slots(&self) -> Vec<ShipSlot> {
        let segments = |section: Section| {
            self.segments(section)
                .iter()
                .enumerate()
                .flat_map(move |(index, segment)| {
                    let slot = SegmentSlot { section, index };
                    let flanks = match segment {
                        DraftSegment::Frame { .. } => [Flank::Left, Flank::Right].map(Some),
                        DraftSegment::CargoPod(_) => [None; 2],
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

    fn thing_in(&self, slot: ShipSlot) -> Option<Thing> {
        let engine = |engine: DraftPart<Engine>| {
            Thing::of_module(Module::Engine(engine.kind), engine.condition)
        };
        let jets =
            |jets: DraftPart<Jets>| Thing::of_module(Module::Jets(jets.kind), jets.condition);
        match slot {
            ShipSlot::Weapon => self.weapon.map(Thing::Weapon),
            ShipSlot::Bow => self.bow.map(|bow| Thing::Module(Module::Bow(bow))),
            ShipSlot::BowJets => self.bow_jets.map(jets),
            ShipSlot::Segment(SegmentSlot { section, index }) => {
                let segment = self.segments(section).get(index).copied();
                segment.map(DraftSegment::thing)
            }
            ShipSlot::FlankEngine(segment, flank) => self.flank_engine(segment, flank).map(engine),
            ShipSlot::NewSegment(_) => None,
            ShipSlot::Core => self.core.map(|core| Thing::Module(Module::Core(core))),
            ShipSlot::Stern => self.has_stern.then_some(Thing::Module(Module::Stern)),
            ShipSlot::SternEngine => self.stern_engine.map(engine),
            ShipSlot::SternJets => self.stern_jets.map(jets),
        }
    }

    /// Puts `thing` into `slot`, instead of what is there. Returns the slot it is in then (a
    /// new segment gets one of its own), or `None` if it doesn't fit there.
    fn fit(&mut self, slot: ShipSlot, thing: Thing) -> Option<ShipSlot> {
        let (module, condition) = match (slot, thing) {
            (ShipSlot::Weapon, Thing::Weapon(kind)) => {
                self.weapon = Some(kind);
                return Some(slot);
            }
            (_, thing) => thing.as_module()?,
        };
        match (slot, module) {
            (ShipSlot::Bow, Module::Bow(bow)) => self.bow = Some(bow),
            (ShipSlot::BowJets, Module::Jets(kind)) => {
                self.bow_jets = Some(DraftPart { kind, condition });
            }
            (ShipSlot::SternJets, Module::Jets(kind)) => {
                self.stern_jets = Some(DraftPart { kind, condition });
            }
            (ShipSlot::Core, Module::Core(core)) => self.core = Some(core),
            (ShipSlot::Stern, Module::Stern) => self.has_stern = true,
            (ShipSlot::SternEngine, Module::Engine(kind)) => {
                self.stern_engine = Some(DraftPart { kind, condition });
            }
            (ShipSlot::FlankEngine(segment, flank), Module::Engine(kind)) => {
                self.set_flank_engine(segment, flank, Some(DraftPart { kind, condition }));
            }
            (ShipSlot::Segment(SegmentSlot { section, index }), module) => {
                let new = new_segment(module, condition)?;
                let old = self.segments_mut(section).get_mut(index)?;
                match (&old, new) {
                    // A frame for a frame keeps the engines on its flanks.
                    (DraftSegment::Frame { .. }, DraftSegment::Frame { .. }) => {}
                    (DraftSegment::Frame { .. } | DraftSegment::CargoPod(_), new) => *old = new,
                }
            }
            (ShipSlot::NewSegment(section), module) => {
                let index = section.new_index(self);
                self.segments_mut(section)
                    .insert(index, new_segment(module, condition)?);
                return Some(ShipSlot::Segment(SegmentSlot { section, index }));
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
        Some(slot)
    }

    /// Takes out what is in `slot`; a segment goes with the engines on it. Returns the slot
    /// at its place then.
    fn empty(&mut self, slot: ShipSlot) -> ShipSlot {
        match slot {
            ShipSlot::Weapon => self.weapon = None,
            ShipSlot::Bow => self.bow = None,
            ShipSlot::BowJets => self.bow_jets = None,
            ShipSlot::Segment(SegmentSlot { section, index }) => {
                let segments = self.segments_mut(section);
                if index < segments.len() {
                    segments.remove(index);
                }
                if index >= segments.len() {
                    return ShipSlot::NewSegment(section);
                }
            }
            ShipSlot::FlankEngine(segment, flank) => self.set_flank_engine(segment, flank, None),
            ShipSlot::NewSegment(_) => {}
            ShipSlot::Core => self.core = None,
            ShipSlot::Stern => self.has_stern = false,
            ShipSlot::SternEngine => self.stern_engine = None,
            ShipSlot::SternJets => self.stern_jets = None,
        }
        slot
    }

    /// Empties the slots whose thing `keep` turns down, but has a whole part in place of a
    /// damaged one if it keeps that.
    fn retain(&mut self, mut keep: impl FnMut(Thing) -> bool) {
        self.bow = self
            .bow
            .filter(|&bow| keep(Thing::Module(Module::Bow(bow))));
        let mut kept_condition = |module: Module, condition: ConditionPercent| {
            [condition, ConditionPercent::WHOLE]
                .into_iter()
                .find(|&condition| keep(Thing::of_module(module, condition)))
        };
        fn keep_part<Kind: Copy>(
            part: &mut Option<DraftPart<Kind>>,
            module: impl Fn(Kind) -> Module,
            mut kept_condition: impl FnMut(Module, ConditionPercent) -> Option<ConditionPercent>,
        ) {
            *part = part.and_then(|DraftPart { kind, condition }| {
                let condition = kept_condition(module(kind), condition)?;
                Some(DraftPart { kind, condition })
            });
        }
        keep_part(&mut self.bow_jets, Module::Jets, &mut kept_condition);
        for segments in [&mut self.fore, &mut self.aft] {
            segments.retain_mut(|segment| match segment {
                DraftSegment::Frame { left, right } => {
                    if kept_condition(Module::Frame, ConditionPercent::WHOLE).is_none() {
                        return false;
                    }
                    for engine in [left, right] {
                        keep_part(engine, Module::Engine, &mut kept_condition);
                    }
                    true
                }
                DraftSegment::CargoPod(condition) => {
                    let kept = kept_condition(Module::CargoPod, *condition);
                    *condition = kept.unwrap_or(*condition);
                    kept.is_some()
                }
            });
        }
        keep_part(&mut self.stern_jets, Module::Jets, &mut kept_condition);
        keep_part(&mut self.stern_engine, Module::Engine, &mut kept_condition);
        self.core = self
            .core
            .filter(|&core| keep(Thing::Module(Module::Core(core))));
        self.has_stern = self.has_stern && keep(Thing::Module(Module::Stern));
        self.weapon = self.weapon.filter(|&kind| keep(Thing::Weapon(kind)));
    }
}

/// A segment of this kind with nothing on its flanks, if `module` is one.
fn new_segment(module: Module, condition: ConditionPercent) -> Option<DraftSegment> {
    match module {
        Module::Frame => Some(DraftSegment::Frame {
            left: None,
            right: None,
        }),
        Module::CargoPod => Some(DraftSegment::CargoPod(condition)),
        Module::Bow(_) | Module::Core(_) | Module::Stern | Module::Engine(_) | Module::Jets(_) => {
            None
        }
    }
}

/// Crystals a step moves between the stash and the hold: they come by the hundred.
pub(super) const CRYSTALS_PER_STEP: u32 = 10;

/// How many of `thing` a step moves between the stash and the hold, at most.
fn step_count(thing: Thing) -> u32 {
    match thing {
        Thing::Crystal(_) => CRYSTALS_PER_STEP,
        Thing::Item(_) | Thing::Weapon(_) | Thing::Module(_) | Thing::DamagedPart(_) => 1,
    }
}

impl LoadoutDraft {
    pub(super) fn of(loadout: &Loadout) -> Self {
        // On the free ship, an own one to switch to starts out in its shape.
        let own_ship = OwnShip::of(&loadout.fitting, loadout.weapon);
        Self {
            ship: match loadout.fitting {
                LoadoutFitting::Free => ShipChoice::Free,
                LoadoutFitting::Owned(..) => ShipChoice::Own,
            },
            free_ship_weapon: (loadout.fitting == LoadoutFitting::Free
                && !loadout.has_free_cannon())
            .then_some(loadout.weapon),
            own_ship,
            carried: loadout.carried.clone(),
        }
    }

    /// The draft without what `stash` lacks. The hold comes first: switching back to the own
    /// ship doesn't take out of the hold what was put there since.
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
        match held.ship {
            ShipChoice::Free => {
                held.free_ship_weapon = held
                    .free_ship_weapon
                    .filter(|&kind| is_held(Thing::Weapon(kind)));
            }
            ShipChoice::Own => held.own_ship.retain(is_held),
        }
        held
    }

    /// The draft on the other ship.
    pub(super) fn switched(&self) -> Self {
        let ship = match self.ship {
            ShipChoice::Free => ShipChoice::Own,
            ShipChoice::Own => ShipChoice::Free,
        };
        Self {
            ship,
            ..self.clone()
        }
    }

    /// The draft in which `thing` is picked for a slot: modules go on the own ship only.
    pub(super) fn picking_for(&self, thing: Thing) -> Self {
        match self.ship {
            ShipChoice::Free if thing.as_module().is_some() => self.switched(),
            ShipChoice::Free | ShipChoice::Own => self.clone(),
        }
    }

    /// The weapon on the turret; `None` if an own ship has none.
    pub(super) fn weapon(&self) -> Option<WeaponKind> {
        match self.ship {
            ShipChoice::Free => Some(self.free_ship_weapon.unwrap_or(Loadout::FREE_WEAPON)),
            ShipChoice::Own => self.own_ship.weapon,
        }
    }

    /// The ship's modules, with basic ones in its empty slots ([`Self::has_stand_ins`]) but no
    /// engine it lacks: what is drawn and what its stats are of.
    pub(super) fn spine(&self) -> Spine {
        match self.ship {
            ShipChoice::Free => Fitting::default().spine().clone(),
            ShipChoice::Own => self.own_ship.spine(),
        }
    }

    /// The condition of the parts of [`Self::spine`].
    pub(super) fn conditions(&self) -> FittedConditions {
        match self.ship {
            ShipChoice::Free => FittedConditions::default(),
            ShipChoice::Own => self.own_ship.conditions(),
        }
    }

    /// The damaged part in `slot`.
    pub(super) fn damaged_part_in(&self, slot: ShipSlot) -> Option<DamagedPart> {
        match self.thing_in(slot)? {
            Thing::DamagedPart(part) => Some(part),
            Thing::Item(_) | Thing::Weapon(_) | Thing::Module(_) | Thing::Crystal(_) => None,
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
            .and_then(|part| self.fitted(slot, Thing::Module(part.module)))
            .map_or_else(|| self.clone(), |(draft, _)| draft)
    }

    /// Whether [`Self::spine`] has basic parts the ship lacks.
    pub(super) fn has_stand_ins(&self) -> bool {
        self.empty_slots().any(|slot| match slot {
            ShipSlot::Bow
            | ShipSlot::BowJets
            | ShipSlot::Core
            | ShipSlot::Stern
            | ShipSlot::SternJets => true,
            ShipSlot::Weapon
            | ShipSlot::Segment(_)
            | ShipSlot::FlankEngine(..)
            | ShipSlot::NewSegment(_)
            | ShipSlot::SternEngine => false,
        })
    }

    fn empty_slots(&self) -> impl Iterator<Item = ShipSlot> {
        self.slots()
            .into_iter()
            .filter(|&slot| self.thing_in(slot).is_none())
    }

    /// The slots that can be changed, front to back. The free ship's modules can't.
    pub(super) fn slots(&self) -> Vec<ShipSlot> {
        match self.ship {
            ShipChoice::Free => vec![ShipSlot::Weapon],
            ShipChoice::Own => self.own_ship.slots(),
        }
    }

    pub(super) fn thing_in(&self, slot: ShipSlot) -> Option<Thing> {
        match (self.ship, slot) {
            (ShipChoice::Free, ShipSlot::Weapon) => self.weapon().map(Thing::Weapon),
            (ShipChoice::Free, _) => None,
            (ShipChoice::Own, slot) => self.own_ship.thing_in(slot),
        }
    }

    /// Whether what is in `slot` can go back to the stash: the free ship's cannon can't.
    pub(super) fn can_empty(&self, slot: ShipSlot) -> bool {
        match self.ship {
            ShipChoice::Free => slot == ShipSlot::Weapon && self.free_ship_weapon.is_some(),
            ShipChoice::Own => self.thing_in(slot).is_some(),
        }
    }

    /// The draft with `thing` in `slot`, and the slot it is in then; what was there is spare
    /// again. `None` if it doesn't fit there.
    pub(super) fn fitted(&self, slot: ShipSlot, thing: Thing) -> Option<(Self, ShipSlot)> {
        let mut draft = self.clone();
        let slot = match draft.ship {
            ShipChoice::Free => match (slot, thing) {
                // It comes with a cannon already.
                (ShipSlot::Weapon, Thing::Weapon(kind)) if kind != Loadout::FREE_WEAPON => {
                    draft.free_ship_weapon = Some(kind);
                    slot
                }
                (
                    _,
                    Thing::Crystal(_)
                    | Thing::Item(_)
                    | Thing::Weapon(_)
                    | Thing::Module(_)
                    | Thing::DamagedPart(_),
                ) => {
                    return None;
                }
            },
            ShipChoice::Own => draft.own_ship.fit(slot, thing)?,
        };
        Some((draft, slot))
    }

    /// The draft with nothing in `slot`, and the slot at its place then.
    pub(super) fn emptied(&self, slot: ShipSlot) -> (Self, ShipSlot) {
        let mut draft = self.clone();
        let slot = match draft.ship {
            ShipChoice::Free => {
                draft.free_ship_weapon = None;
                slot
            }
            ShipChoice::Own => draft.own_ship.empty(slot),
        };
        (draft, slot)
    }

    pub(super) fn takes(&self, slot: ShipSlot, thing: Thing) -> bool {
        self.fitted(slot, thing).is_some()
    }

    /// Where `thing` most likely goes: an empty slot if there is one, the stern before the
    /// flanks, and new segments behind the core.
    pub(super) fn best_slot(&self, thing: Thing) -> Option<ShipSlot> {
        self.slots()
            .into_iter()
            .filter(|&slot| self.takes(slot, thing))
            .min_by_key(|&slot| {
                let preferred = matches!(
                    slot,
                    ShipSlot::SternEngine | ShipSlot::NewSegment(Section::Aft)
                );
                (self.thing_in(slot).is_some(), !preferred)
            })
    }

    /// What it takes out of the stash.
    pub(super) fn gear(&self) -> Gear {
        let mut gear = self.carried.clone();
        for slot in self.slots() {
            if self.can_empty(slot)
                && let Some(thing) = self.thing_in(slot)
            {
                gear.push(thing);
            }
        }
        gear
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
    /// the ship.
    pub(super) fn with_carried(
        &self,
        thing: Thing,
        stash: &Stash,
        hold_config: &HoldConfig,
        modules: &ModuleConfig,
    ) -> Option<Self> {
        match thing {
            Thing::Crystal(_) | Thing::Item(_) | Thing::Weapon(_) => {}
            Thing::Module(_) | Thing::DamagedPart(_) => return None,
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
        let mut problems: Vec<DraftProblem> = self
            .empty_slots()
            .filter(|slot| match slot {
                ShipSlot::Weapon
                | ShipSlot::Bow
                | ShipSlot::BowJets
                | ShipSlot::Core
                | ShipSlot::Stern
                | ShipSlot::SternJets => true,
                // Which are optional; the fitting below needs one engine somewhere.
                ShipSlot::Segment(_)
                | ShipSlot::FlankEngine(..)
                | ShipSlot::NewSegment(_)
                | ShipSlot::SternEngine => false,
            })
            .map(DraftProblem::Empty)
            .collect();
        let fitting = match self.ship {
            ShipChoice::Free => Ok(LoadoutFitting::Free),
            ShipChoice::Own => Fitting::new(self.spine())
                .map(|fitting| LoadoutFitting::Owned(fitting, self.conditions())),
        };
        let has_core = !problems.contains(&DraftProblem::Empty(ShipSlot::Core));
        match fitting {
            Err(FittingError::NoEngine) => {
                problems.push(DraftProblem::Empty(ShipSlot::SternEngine));
            }
            // What the core to come supplies is open.
            Err(FittingError::OverPowerBudget { draw, budget }) if has_core => {
                problems.push(DraftProblem::OverPowerBudget { draw, budget });
            }
            Err(FittingError::TooLong { segments, max }) if has_core => {
                problems.push(DraftProblem::TooLong { segments, max });
            }
            Ok(_) | Err(FittingError::OverPowerBudget { .. } | FittingError::TooLong { .. }) => {}
        }
        if !self.overflow(hold_config, modules).is_empty() {
            problems.push(DraftProblem::HoldTooSmall);
        }
        match (fitting, self.weapon()) {
            (Ok(fitting), Some(weapon)) if problems.is_empty() => Ok(Loadout {
                fitting,
                weapon,
                carried: self.carried.clone(),
            }),
            _ => Err(problems),
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub(in super::super) const KIT: Thing = Thing::Item(ItemKind::RepairKit);
    const CANNON: Thing = Thing::Weapon(WeaponKind::Cannon);
    const LAUNCHER: Thing = Thing::Weapon(WeaponKind::GrenadeLauncher);
    const FRAME: Thing = Thing::Module(Module::Frame);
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
            fitting: LoadoutFitting::whole(stock.fitting()),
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

    /// An own ship with nothing on it.
    pub(in super::super) fn bare_draft() -> LoadoutDraft {
        LoadoutDraft::of(&Loadout::default())
            .switched()
            .held_by(&Stash::default())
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
            weapon: WeaponKind::GrenadeLauncher,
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
    fn crystals_move_by_the_ten() {
        const COMMON: Thing = Thing::Crystal(CrystalKind::Common);
        let (hold_config, modules) = configs();
        let stash_of = |count| {
            let mut crystals = Gear::default();
            crystals.add(COMMON, count);
            let mut stash = Stash::default();
            stash.put(&crystals);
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

    /// Built up from nothing, one thing at a time out of the stash.
    #[test]
    fn an_own_ship_is_built_slot_by_slot() {
        let (hold_config, _) = configs();
        let mut draft = bare_draft();
        let light = owned(StockFitting::Light);
        let mut stash = Stash::default();
        stash.put(&light.gear());
        assert_eq!(draft.gear(), Gear::default());
        let missing = loadout(&draft).unwrap_err();
        assert_eq!(missing.len(), 7, "{missing:?}");

        for (thing, _) in light.gear().entries() {
            assert!(loadout(&draft).is_err());
            let spare = draft.spare_count(&stash, thing);
            let slot = draft.best_slot(thing).expect("an empty slot");
            assert_eq!(draft.thing_in(slot), None, "{thing:?}");
            draft = put(&draft, slot, thing);
            assert_eq!(draft.thing_in(slot), Some(thing));
            assert_eq!(draft.spare_count(&stash, thing), spare - 1);
        }
        assert_eq!(loadout(&draft), Ok(light));
        assert_eq!(draft.held_by(&stash), draft);
        assert!(hold_config.gear_grams(&draft.carried) == 0);
    }

    #[test]
    fn what_was_in_the_slot_goes_back_to_the_stash() {
        let (draft, mut stash) = own_draft(StockFitting::Light);
        stash.put(&stash_gear(&[VECTORED]));
        assert_eq!(draft.spare_count(&stash, LARGE), 0);
        assert_eq!(draft.spare_count(&stash, VECTORED), 1);

        let draft = put(&draft, ShipSlot::SternEngine, VECTORED);
        assert_eq!(draft.spare_count(&stash, LARGE), 1);
        assert_eq!(draft.spare_count(&stash, VECTORED), 0);

        let (draft, _) = draft.emptied(ShipSlot::SternEngine);
        assert_eq!(draft.spare_count(&stash, VECTORED), 1);
        assert_eq!(
            loadout(&draft),
            Err(vec![DraftProblem::Empty(ShipSlot::SternEngine)])
        );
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
        let (without_pod, next) = podded.emptied(slot);
        assert_eq!(without_pod, engined);
        assert_eq!(next, slot, "the frame moved up");
        assert_eq!(engined.emptied(slot), (light.clone(), new_aft));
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
        assert_eq!(takers(CANNON), 1);
        assert_eq!(takers(LARGE), 5);
        assert_eq!(takers(FRAME), 4);
        assert_eq!(takers(Thing::Module(Module::Jets(Jets::Strong))), 2);
        assert_eq!(takers(Thing::Module(Module::Stern)), 1);
        assert_eq!(takers(KIT), 0);
    }

    #[test]
    fn the_free_ship_only_changes_its_weapon() {
        let stash = stash_with(&[LAUNCHER, CANNON]);
        let free = LoadoutDraft::of(&Loadout::default());
        assert_eq!(free.slots(), [ShipSlot::Weapon]);
        assert_eq!(free.thing_in(ShipSlot::Weapon), Some(CANNON));
        assert!(!free.can_empty(ShipSlot::Weapon), "it comes with the ship");
        assert!(!free.takes(ShipSlot::Weapon, CANNON), "it has one");
        assert_eq!(free.spare_count(&stash, CANNON), 1);

        let armed = put(&free, ShipSlot::Weapon, LAUNCHER);
        assert_eq!(armed.spare_count(&stash, LAUNCHER), 0);
        assert_eq!(loadout(&armed).unwrap().weapon, WeaponKind::GrenadeLauncher);
        assert_eq!(armed.emptied(ShipSlot::Weapon).0, free);
        assert_eq!(armed.held_by(&Stash::default()), free, "launcher gone");
    }

    /// The own ship is kept while the free one flies, but its parts are spare then.
    #[test]
    fn switching_ships_and_back() {
        let (own, stash) = own_draft(StockFitting::Light);
        let free = own.switched();
        assert_eq!(loadout(&free), Ok(Loadout::default()));
        assert_eq!(free.spare_count(&stash, CANNON), 1);
        assert_eq!(free.switched().held_by(&stash), own);

        let (hold_config, modules) = configs();
        let carrying = free
            .with_carried(CANNON, &stash, &hold_config, &modules)
            .unwrap();
        let back = carrying.switched().held_by(&stash);
        assert_eq!(back.carried.weapon_count(WeaponKind::Cannon), 1);
        assert_eq!(
            loadout(&back),
            Err(vec![DraftProblem::Empty(ShipSlot::Weapon)])
        );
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
        let (smaller, _) = draft.emptied(pod);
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
        let (coreless, _) = draft.emptied(ShipSlot::Core);
        assert_eq!(
            loadout(&coreless),
            Err(vec![DraftProblem::Empty(ShipSlot::Core)])
        );
    }

    /// The light ship with its engine at 60 %, and a stash that holds just that.
    fn worn_draft() -> (LoadoutDraft, Stash) {
        let loadout = Loadout {
            fitting: LoadoutFitting::Owned(
                StockFitting::Light.fitting(),
                FittedConditions::new([ConditionPercent::new(60)]),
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
    /// unasked.
    #[test]
    fn a_slot_takes_a_whole_spare_but_no_damaged_one() {
        let (worn, _) = worn_draft();
        let (whole, mut stash) = own_draft(StockFitting::Light);
        assert_eq!(worn.held_by(&stash), whole);

        assert_eq!(stash.take(&stash_gear(&[LARGE])), Ok(()));
        stash.put(&stash_gear(&[Thing::DamagedPart(worn_engine())]));
        let held = whole.held_by(&stash);
        assert_eq!(held.thing_in(ShipSlot::SternEngine), None);
        assert_eq!(
            held.spare_count(&stash, Thing::DamagedPart(worn_engine())),
            1
        );
        let empty = DraftProblem::Empty(ShipSlot::SternEngine);
        assert_eq!(loadout(&held), Err(vec![empty]));
        let damaged = Thing::DamagedPart(worn_engine());
        assert_eq!(put(&held, ShipSlot::SternEngine, damaged), worn);
    }
}
