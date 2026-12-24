//! What of a ship is its player's own (`docs/PLAN.md` §11.4, §11.8). Every ship is the free one
//! with [`OwnParts`] in some of its slots, or none: a slot without one has the free ship's part,
//! so there is no ship with a hole in it. Only own parts are gear, which comes out of the stash
//! and is at risk in a match; the free ones are never stashed, dropped, banked or lost.

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::fitting::{
    Bow, Core, Engine, Fitting, FittingError, Jets, Module, Segment, Spine, Stern,
};
use crate::hold::Thing;
use crate::loadout::{ExtractedPart, Gear};
use crate::part_damage::{ConditionPercent, FittedConditions, PartConditions};
use crate::ship_stats::{ModuleConfig, ShipStats};

/// The player's own parts on the free ship, front to back, before they are checked.
#[derive(Reflect, Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnParts {
    pub bow: Option<Bow>,
    pub bow_jets: Option<OwnPart<Jets>>,
    /// Between the bow and the core, where the free ship has nothing.
    pub fore: Vec<OwnSegment>,
    pub core: Option<Core>,
    /// Between the core and [`Self::last_segment`], where the free ship has nothing.
    pub aft: Vec<OwnSegment>,
    pub last_segment: LastSegment,
    /// There is one kind of stern, so an own one flies like the free one.
    pub has_own_stern: bool,
    pub stern_jets: Option<OwnPart<Jets>>,
    pub stern_engine: Option<OwnPart<Engine>>,
}

/// An own engine or pair of jets.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnPart<Kind> {
    pub kind: Kind,
    pub condition: ConditionPercent,
}

/// An own [`Segment`], with the condition of its parts.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OwnSegment {
    /// The free ship has no frame, so what is on its flanks is always the player's own.
    Frame {
        left: Option<OwnPart<Engine>>,
        right: Option<OwnPart<Engine>>,
    },
    CargoPod(ConditionPercent),
}

/// The segment in front of the stern, where the free ship has its cargo pod.
#[derive(Reflect, Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LastSegment {
    #[default]
    FreePod,
    /// Without the free pod, for a shorter and lighter ship.
    LeftOff,
    Own(OwnSegment),
}

impl OwnSegment {
    fn segment(self) -> Segment {
        match self {
            OwnSegment::Frame { left, right } => Segment::Frame {
                left: left.map(|engine| engine.kind),
                right: right.map(|engine| engine.kind),
            },
            OwnSegment::CargoPod(_) => Segment::CargoPod,
        }
    }

    /// It and the engines on its flanks.
    fn parts(self) -> Vec<LoadoutPart> {
        match self {
            OwnSegment::Frame { left, right } => {
                let engines = [left, right].into_iter().flatten();
                let engines = engines.map(|engine| LoadoutPart {
                    module: Module::Engine(engine.kind),
                    owner: Owner::Player(engine.condition),
                });
                [LoadoutPart::own(Module::Frame)]
                    .into_iter()
                    .chain(engines)
                    .collect()
            }
            OwnSegment::CargoPod(condition) => vec![LoadoutPart {
                module: Module::CargoPod,
                owner: Owner::Player(condition),
            }],
        }
    }

    /// Takes off what `kept` turns down; returns whether the segment itself stays.
    fn retain(
        &mut self,
        kept: &mut impl FnMut(Module, ConditionPercent) -> Option<ConditionPercent>,
    ) -> bool {
        match self {
            OwnSegment::Frame { left, right } => {
                if kept(Module::Frame, ConditionPercent::WHOLE).is_none() {
                    return false;
                }
                for engine in [left, right] {
                    retain_part(engine, Module::Engine, kept);
                }
                true
            }
            OwnSegment::CargoPod(condition) => {
                let left = kept(Module::CargoPod, *condition);
                *condition = left.unwrap_or(*condition);
                left.is_some()
            }
        }
    }

    fn conditions_mut(&mut self) -> Vec<(Module, &mut ConditionPercent)> {
        match self {
            OwnSegment::Frame { left, right } => [left, right]
                .into_iter()
                .flatten()
                .map(|engine| (Module::Engine(engine.kind), &mut engine.condition))
                .collect(),
            OwnSegment::CargoPod(condition) => vec![(Module::CargoPod, condition)],
        }
    }
}

fn retain_part<Kind: Copy>(
    part: &mut Option<OwnPart<Kind>>,
    module: impl Fn(Kind) -> Module,
    kept: &mut impl FnMut(Module, ConditionPercent) -> Option<ConditionPercent>,
) {
    *part = part.and_then(|OwnPart { kind, condition }| {
        let condition = kept(module(kind), condition)?;
        Some(OwnPart { kind, condition })
    });
}

/// Whose a part of a ship is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Owner {
    /// The free ship's, always whole at the start of a match.
    FreeShip,
    Player(ConditionPercent),
}

/// A module of a ship, and whose it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LoadoutPart {
    module: Module,
    owner: Owner,
}

impl LoadoutPart {
    fn own(module: Module) -> Self {
        let owner = Owner::Player(ConditionPercent::WHOLE);
        Self { module, owner }
    }

    fn free(module: Module) -> Self {
        let owner = Owner::FreeShip;
        Self { module, owner }
    }
}

impl OwnParts {
    /// All of `fitting` as own parts in these `conditions`. Without an engine at the stern it
    /// has the free one there.
    pub fn of_fitting(fitting: &Fitting, conditions: &FittedConditions) -> Self {
        let spine = fitting.spine();
        let segments = |segments: &[Segment]| -> Vec<OwnSegment> {
            let whole = ConditionPercent::WHOLE;
            let engine = |engine: Option<Engine>| {
                engine.map(|kind| OwnPart {
                    kind,
                    condition: whole,
                })
            };
            let segments = segments.iter();
            segments
                .map(|segment| match *segment {
                    Segment::Frame { left, right } => OwnSegment::Frame {
                        left: engine(left),
                        right: engine(right),
                    },
                    Segment::CargoPod => OwnSegment::CargoPod(whole),
                })
                .collect()
        };
        let mut aft = segments(&spine.aft);
        let last_segment = aft.pop().map_or(LastSegment::LeftOff, LastSegment::Own);
        let jets = |kind| {
            Some(OwnPart {
                kind,
                condition: ConditionPercent::WHOLE,
            })
        };
        let mut own = Self {
            bow: Some(spine.bow),
            bow_jets: jets(spine.bow_jets),
            fore: segments(&spine.fore),
            core: Some(spine.core),
            aft,
            last_segment,
            has_own_stern: true,
            stern_jets: jets(spine.stern.jets),
            stern_engine: spine.stern.engine.map(|kind| OwnPart {
                kind,
                condition: ConditionPercent::WHOLE,
            }),
        };
        for (part, (_, condition)) in own.conditions_mut().into_iter().enumerate() {
            *condition = conditions.get(part);
        }
        own
    }

    /// The whole ship: these parts, and the free ship's in the other slots.
    pub fn spine(&self) -> Spine {
        let free = Fitting::default().spine().clone();
        let segments = |segments: &[OwnSegment]| -> Vec<Segment> {
            segments.iter().map(|segment| segment.segment()).collect()
        };
        let mut aft = segments(&self.aft);
        match self.last_segment {
            LastSegment::FreePod => aft.push(Segment::CargoPod),
            LastSegment::LeftOff => {}
            LastSegment::Own(segment) => aft.push(segment.segment()),
        }
        Spine {
            bow: self.bow.unwrap_or(free.bow),
            bow_jets: self.bow_jets.map_or(free.bow_jets, |jets| jets.kind),
            fore: segments(&self.fore),
            core: self.core.unwrap_or(free.core),
            aft,
            stern: Stern {
                engine: self
                    .stern_engine
                    .map(|engine| engine.kind)
                    .or(free.stern.engine),
                jets: self.stern_jets.map_or(free.stern.jets, |jets| jets.kind),
            },
        }
    }

    /// Every module of the ship and whose it is, in the order of [`Spine::modules`].
    fn all_parts(&self) -> Vec<LoadoutPart> {
        let spine = self.spine();
        let hull = |module, is_own| match is_own {
            true => LoadoutPart::own(module),
            false => LoadoutPart::free(module),
        };
        let breakable = |module, condition: Option<ConditionPercent>| LoadoutPart {
            module,
            owner: condition.map_or(Owner::FreeShip, Owner::Player),
        };
        let segments = |segments: &[OwnSegment]| -> Vec<LoadoutPart> {
            segments
                .iter()
                .flat_map(|segment| segment.parts())
                .collect()
        };
        let jets = |kind, own: Option<OwnPart<Jets>>| {
            breakable(Module::Jets(kind), own.map(|jets| jets.condition))
        };
        let mut parts = vec![
            hull(Module::Bow(spine.bow), self.bow.is_some()),
            jets(spine.bow_jets, self.bow_jets),
        ];
        parts.extend(segments(&self.fore));
        parts.push(hull(Module::Core(spine.core), self.core.is_some()));
        parts.extend(segments(&self.aft));
        parts.extend(match self.last_segment {
            LastSegment::FreePod => vec![LoadoutPart::free(Module::CargoPod)],
            LastSegment::LeftOff => vec![],
            LastSegment::Own(segment) => segment.parts(),
        });
        parts.push(hull(Module::Stern, self.has_own_stern));
        parts.push(jets(spine.stern.jets, self.stern_jets));
        parts.extend(spine.stern.engine.map(|kind| {
            let own = self.stern_engine.map(|engine| engine.condition);
            breakable(Module::Engine(kind), own)
        }));
        parts
    }

    /// [`Self::all_parts`], those that can break with their place in
    /// [`Spine::breakable_modules`], which has the jets last.
    fn placed_parts(&self) -> Vec<(LoadoutPart, Option<usize>)> {
        let is_jets = |part: &LoadoutPart| matches!(part.module, Module::Jets(_));
        let parts = self.all_parts();
        let breakable = parts.iter().filter(|part| part.module.can_break());
        let mut next_jets = breakable.filter(|part| !is_jets(part)).count();
        let mut next = 0;
        let placed = parts.into_iter().map(|part| {
            let place = part.module.can_break().then(|| {
                let counter = match is_jets(&part) {
                    true => &mut next_jets,
                    false => &mut next,
                };
                *counter += 1;
                *counter - 1
            });
            (part, place)
        });
        placed.collect()
    }

    /// The own parts that can break, in the order of [`Spine::breakable_modules`].
    fn conditions_mut(&mut self) -> Vec<(Module, &mut ConditionPercent)> {
        let last = match &mut self.last_segment {
            LastSegment::FreePod | LastSegment::LeftOff => None,
            LastSegment::Own(segment) => Some(segment),
        };
        let segments = self.fore.iter_mut().chain(&mut self.aft).chain(last);
        let mut conditions: Vec<_> = segments.flat_map(OwnSegment::conditions_mut).collect();
        let engine = self.stern_engine.as_mut();
        conditions
            .extend(engine.map(|engine| (Module::Engine(engine.kind), &mut engine.condition)));
        let jets = [&mut self.bow_jets, &mut self.stern_jets];
        let jets = jets.into_iter().flatten();
        conditions.extend(jets.map(|jets| (Module::Jets(jets.kind), &mut jets.condition)));
        conditions
    }

    /// The condition of every part of the ship that can break.
    pub fn conditions(&self) -> FittedConditions {
        let mut parts = self.placed_parts();
        parts.retain(|(_, place)| place.is_some());
        parts.sort_by_key(|&(_, place)| place);
        FittedConditions::new(parts.into_iter().map(|(part, _)| match part.owner {
            Owner::FreeShip => ConditionPercent::WHOLE,
            Owner::Player(condition) => condition,
        }))
    }

    /// The modules that come out of the stash.
    pub fn gear(&self) -> Gear {
        let mut gear = Gear::default();
        for part in self.all_parts() {
            match part.owner {
                Owner::FreeShip => {}
                Owner::Player(condition) => gear.push(Thing::of_module(part.module, condition)),
            }
        }
        gear
    }

    /// Takes off the parts `keep` turns down, so that the free ship's take their places; a frame
    /// goes with the engines on it. For a damaged part it asks for a whole one next.
    pub fn retain(&mut self, mut keep: impl FnMut(Thing) -> bool) {
        let mut kept = |module: Module, condition: ConditionPercent| {
            [condition, ConditionPercent::WHOLE]
                .into_iter()
                .find(|&condition| keep(Thing::of_module(module, condition)))
        };
        let whole = ConditionPercent::WHOLE;
        self.bow = self
            .bow
            .filter(|&bow| kept(Module::Bow(bow), whole).is_some());
        self.core = self
            .core
            .filter(|&core| kept(Module::Core(core), whole).is_some());
        self.has_own_stern = self.has_own_stern && kept(Module::Stern, whole).is_some();
        for segments in [&mut self.fore, &mut self.aft] {
            segments.retain_mut(|segment| segment.retain(&mut kept));
        }
        if let LastSegment::Own(segment) = &mut self.last_segment
            && !segment.retain(&mut kept)
        {
            self.last_segment = LastSegment::FreePod;
        }
        retain_part(&mut self.stern_engine, Module::Engine, &mut kept);
        retain_part(&mut self.bow_jets, Module::Jets, &mut kept);
        retain_part(&mut self.stern_jets, Module::Jets, &mut kept);
    }
}

/// Checked [`OwnParts`]: with the free ship's parts in the other slots they make a [`Fitting`].
/// The default has none, which is the free ship.
#[derive(Reflect, Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "SavedFitting", into = "SavedFitting")]
pub struct LoadoutFitting {
    own_parts: OwnParts,
}

/// How a [`LoadoutFitting`] is written, to a profile's file and over the network.
#[derive(Serialize, Deserialize)]
#[serde(rename = "LoadoutFitting")]
enum SavedFitting {
    /// Only read: in profiles from when a ship was the free one or all the player's own.
    Free,
    /// Only read, like [`Self::Free`]; without the conditions from before damage lasted.
    Owned(Fitting, #[serde(default)] FittedConditions),
    OwnParts(OwnParts),
}

impl TryFrom<SavedFitting> for LoadoutFitting {
    type Error = FittingError;

    fn try_from(saved: SavedFitting) -> Result<Self, Self::Error> {
        Self::new(match saved {
            SavedFitting::Free => OwnParts::default(),
            SavedFitting::Owned(fitting, conditions) => OwnParts::of_fitting(&fitting, &conditions),
            SavedFitting::OwnParts(own_parts) => own_parts,
        })
    }
}

impl From<LoadoutFitting> for SavedFitting {
    fn from(fitting: LoadoutFitting) -> Self {
        SavedFitting::OwnParts(fitting.own_parts)
    }
}

impl LoadoutFitting {
    pub fn new(own_parts: OwnParts) -> Result<Self, FittingError> {
        Fitting::new(own_parts.spine())?;
        Ok(Self { own_parts })
    }

    /// `fitting` with every part the player's own, in these `conditions`.
    pub fn all_own(fitting: &Fitting, conditions: &FittedConditions) -> Self {
        Self::new(OwnParts::of_fitting(fitting, conditions))
            .expect("the parts of a fitting make one again")
    }

    /// `fitting` with every part the player's own and whole.
    pub fn whole(fitting: &Fitting) -> Self {
        Self::all_own(fitting, &FittedConditions::default())
    }

    pub fn own_parts(&self) -> &OwnParts {
        &self.own_parts
    }

    /// What the ship is built from.
    pub fn fitting(&self) -> Fitting {
        Fitting::new(self.own_parts.spine()).expect("checked in `LoadoutFitting::new`")
    }

    /// The condition its parts start a match in.
    pub fn conditions(&self) -> FittedConditions {
        self.own_parts.conditions()
    }

    /// The modules it takes out of the stash.
    pub fn gear(&self) -> Gear {
        self.own_parts.gear()
    }

    /// What is left of [`Self::gear`] on a ship whose parts are in these `conditions`: broken
    /// ones are gone.
    pub(crate) fn gear_left(&self, conditions: &PartConditions) -> Gear {
        let mut gear = Gear::default();
        for (part, place) in self.own_parts.placed_parts() {
            let Owner::Player(_) = part.owner else {
                continue;
            };
            let left = place.and_then(|place| conditions.get(place));
            if let Some(left) = left.map_or(Some(ConditionPercent::WHOLE), ConditionPercent::of) {
                gear.push(Thing::of_module(part.module, left));
            }
        }
        gear
    }

    /// What became of each own part that can break of a ship whose parts are in these
    /// `conditions`, in the order of [`Spine::breakable_modules`].
    pub(crate) fn extracted_parts(&self, conditions: &PartConditions) -> Vec<ExtractedPart> {
        let mut parts = self.own_parts.placed_parts();
        parts.sort_by_key(|&(_, place)| place);
        let parts = parts.into_iter().filter_map(|(part, place)| {
            let condition = conditions.get(place?)?;
            match part.owner {
                Owner::FreeShip => None,
                Owner::Player(_) => Some(ExtractedPart {
                    module: part.module,
                    condition: ConditionPercent::of(condition),
                }),
            }
        });
        parts.collect()
    }

    /// The own parts in the condition a match left them in. A broken one is whole again: only
    /// another one can take its place. Nothing changes if `parts` aren't this ship's.
    pub fn follow_extracted(&mut self, parts: &[ExtractedPart]) {
        let own = self.own_parts.conditions_mut();
        let modules = own.iter().map(|&(module, _)| module);
        if !modules.eq(parts.iter().map(|part| part.module)) {
            return;
        }
        for ((_, condition), part) in own.into_iter().zip(parts) {
            *condition = part.condition.unwrap_or(ConditionPercent::WHOLE);
        }
    }

    /// What its hold takes at the start of a match: a damaged cargo pod has less room.
    pub fn hold_capacity_grams(&self, config: &ModuleConfig) -> u32 {
        let stats = ShipStats::new(&self.fitting(), config);
        let conditions = PartConditions::of_fitted(&stats, &self.conditions());
        stats.output(&conditions, config).hold_capacity_grams
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fitting::StockFitting;

    fn own<Kind>(kind: Kind, percent: u8) -> OwnPart<Kind> {
        OwnPart {
            kind,
            condition: ConditionPercent::new(percent),
        }
    }

    /// A ram bow, a frame with one engine and worn stern jets on the free ship.
    fn mixed() -> OwnParts {
        OwnParts {
            bow: Some(Bow::Ram),
            fore: vec![OwnSegment::Frame {
                left: Some(own(Engine::Small, 70)),
                right: None,
            }],
            stern_jets: Some(own(Jets::Strong, 40)),
            ..default()
        }
    }

    #[test]
    fn a_slot_without_an_own_part_has_the_free_ships() {
        let free = LoadoutFitting::default();
        assert_eq!(free.fitting(), Fitting::default());
        assert!(free.gear().is_empty());

        let mixed = LoadoutFitting::new(mixed()).unwrap();
        let mut spine = Fitting::default().spine().clone();
        spine.bow = Bow::Ram;
        spine.fore = vec![Segment::Frame {
            left: Some(Engine::Small),
            right: None,
        }];
        spine.stern.jets = Jets::Strong;
        assert_eq!(mixed.fitting().spine(), &spine);
        let gear = mixed.gear();
        assert_eq!(gear.modules, [Module::Bow(Bow::Ram), Module::Frame]);
        assert_eq!(gear.damaged_parts.len(), 2);
        // The frame's engine, the free pod, engine and bow jets, the stern's jets.
        let conditions = [70, 100, 100, 100, 40].map(ConditionPercent::new);
        assert_eq!(mixed.conditions(), FittedConditions::new(conditions));
    }

    /// The two lists of a ship's modules go together part by part.
    #[test]
    fn the_parts_are_in_the_order_of_the_spine() {
        let mut ships = vec![OwnParts::default(), mixed()];
        for stock in StockFitting::ALL {
            let whole = FittedConditions::default();
            ships.push(OwnParts::of_fitting(&stock.fitting(), &whole));
        }
        for mut ship in ships {
            let spine = ship.spine();
            let parts = ship.placed_parts();
            let modules: Vec<Module> = parts.iter().map(|(part, _)| part.module).collect();
            assert_eq!(modules, spine.modules());
            let breakable = spine.breakable_modules();
            for (part, place) in &parts {
                assert_eq!(place.map(|place| breakable[place]), {
                    part.module.can_break().then_some(part.module)
                });
            }
            let mut own: Vec<_> = parts
                .iter()
                .filter(|(part, place)| part.owner != Owner::FreeShip && place.is_some())
                .collect();
            own.sort_by_key(|(_, place)| *place);
            let own: Vec<Module> = own.iter().map(|(part, _)| part.module).collect();
            let conditions = ship.conditions_mut().into_iter();
            assert_eq!(
                conditions.map(|(module, _)| module).collect::<Vec<_>>(),
                own
            );
        }
    }

    #[test]
    fn a_ship_all_of_own_parts_is_the_fitting_they_came_from() {
        for stock in StockFitting::ALL {
            let fitting = stock.fitting();
            let own = LoadoutFitting::whole(&fitting);
            assert_eq!(own.fitting(), fitting);
            assert_eq!(own.gear().modules, fitting.spine().modules());
        }
    }

    /// A broken free part is no one's loss, and a damaged one no one's gain.
    #[test]
    fn only_own_parts_are_left_or_extracted() {
        let ship = LoadoutFitting::new(mixed()).unwrap();
        let config = ModuleConfig::default();
        let stats = ShipStats::new(&ship.fitting(), &config);
        let mut conditions = PartConditions::whole(&stats);
        conditions.set_shares(&[0.0, 0.5, 0.0, 0.5, 0.2]);
        let gear = ship.gear_left(&conditions);
        assert_eq!(gear.modules, [Module::Bow(Bow::Ram), Module::Frame]);
        let jets = Module::Jets(Jets::Strong);
        let worn = Thing::of_module(jets, ConditionPercent::new(20));
        assert_eq!(gear.damaged_parts.len(), 1);
        assert_eq!(gear.count_of(worn), 1);

        let parts = ship.extracted_parts(&conditions);
        let engine = Module::Engine(Engine::Small);
        let listed: Vec<_> = parts
            .iter()
            .map(|part| (part.module, part.condition))
            .collect();
        let left = ConditionPercent::new(20);
        assert_eq!(listed, [(engine, None), (jets, Some(left))]);
        let mut after = ship.clone();
        after.follow_extracted(&parts);
        assert_eq!(after.own_parts().stern_jets, Some(own(Jets::Strong, 20)));
        assert_eq!(after.fitting(), ship.fitting());
    }

    /// The network and the profile files can't smuggle in an invalid ship.
    #[test]
    fn deserializing_checks_the_ship() {
        let valid = LoadoutFitting::new(mixed()).unwrap();
        let bytes = postcard::to_allocvec(&valid).unwrap();
        let read: LoadoutFitting = postcard::from_bytes(&bytes).unwrap();
        assert_eq!(read, valid);

        // More than the free core supplies.
        let vectored = Some(own(Jets::Vectored, 100));
        let too_much = OwnParts {
            bow_jets: vectored,
            stern_jets: vectored,
            stern_engine: Some(own(Engine::Vectored, 100)),
            ..default()
        };
        let error = FittingError::OverPowerBudget {
            draw: 12,
            budget: 9,
        };
        assert_eq!(LoadoutFitting::new(too_much.clone()), Err(error));
        let bytes = postcard::to_allocvec(&SavedFitting::OwnParts(too_much)).unwrap();
        assert!(postcard::from_bytes::<LoadoutFitting>(&bytes).is_err());
    }
}
