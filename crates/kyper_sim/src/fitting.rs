//! What a ship is built from (`docs/PLAN.md` §11.4): a [`Fitting`] of modules along a
//! spine, from the bow to the stern, with the core somewhere between.
//!
//! Modules join at connectors, and a module only fits its kind of connector, which the
//! types enforce: spine sections join end to end (`Structural`), so they are the
//! [`Spine`]'s sections in order; an engine connector (facing aft) holds an
//! `Option<Engine>` and nothing else; the jet mounts on the bow and the stern hold the
//! manoeuvring [`Jets`]. The core carries the one 360° dorsal turret mount
//! (`Hardpoint`); turret modules on hardpoints of their own and `Utility` modules come
//! later (§11.7).
//!
//! The rest is checked once, by [`Fitting::new`]: the modules draw no more power than the core
//! supplies (only vectored engines and jets draw any), the spine is no longer than the core allows, and the ship has an engine.
//! A [`Fitting`] can't be built (or deserialized) any other way, so every fitting flies.
//!
//! What a fitting weighs and how it flies follows from it with the module numbers in
//! [`ModuleConfig`](crate::ship_stats::ModuleConfig): see [`ShipStats`](crate::ship_stats::ShipStats).

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

/// The modules of a ship, front to back, before they are checked.
#[derive(Reflect, Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Spine {
    pub bow: Bow,
    /// The manoeuvring jets on the bow's flanks. Profiles from before jets were modules
    /// load with the basic ones.
    #[serde(default)]
    pub bow_jets: Jets,
    /// Between the bow and the core, front to back.
    pub fore: Vec<Segment>,
    pub core: Core,
    /// Between the core and the stern, front to back.
    pub aft: Vec<Segment>,
    pub stern: Stern,
}

/// The front of the spine, one per ship: it carries the retros and a jet mount, and takes
/// the hits a ship flies into (`docs/PLAN.md` §3.3).
#[derive(
    Reflect,
    Debug,
    Default,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    Serialize,
    Deserialize,
)]
pub enum Bow {
    #[default]
    Basic,
    /// Reinforced for ramming: heavier, takes less from what it hits and deals more.
    Ram,
    /// Finds out what the ship the turret is on carries ([`crate::scan`]).
    Scanner,
    /// Opens the hatches of derelicts twice as fast
    /// ([`SalvageConfig::salvage_ticks`](crate::salvage::SalvageConfig::salvage_ticks)).
    Salvage,
}

impl Bow {
    pub const ALL: [Bow; 4] = [Bow::Basic, Bow::Ram, Bow::Scanner, Bow::Salvage];
}

/// Manoeuvring jets, a pair on the flanks of the bow or the stern: they push the ship
/// sideways and, fore and aft of the centre of mass, turn it.
#[derive(
    Reflect,
    Debug,
    Default,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    Serialize,
    Deserialize,
)]
pub enum Jets {
    #[default]
    Basic,
    /// More than twice the thrust, for a little more weight: quicker turns and strafing.
    Strong,
    /// Jets on gimbals: they swivel to push forwards and backwards too, not just sideways.
    Vectored,
}

impl Jets {
    pub const ALL: [Jets; 3] = [Jets::Basic, Jets::Strong, Jets::Vectored];

    /// Power the pair draws from the core.
    pub fn power(self) -> u32 {
        match self {
            Jets::Basic | Jets::Strong => 0,
            Jets::Vectored => 3,
        }
    }
}

/// The flight computer and reactor, one per ship: it sets the power budget and how long the spine
/// may be. Better cores are a progression step (§11.4).
#[derive(
    Reflect,
    Debug,
    Default,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    Serialize,
    Deserialize,
)]
pub enum Core {
    #[default]
    Basic,
    /// Power for three vectored engines, or one and vectored jets on both mounts, but
    /// bigger and heavier.
    Large,
    /// The most power, for three vectored engines and vectored jets on both mounts; the
    /// biggest and heaviest core.
    Fusion,
}

impl Core {
    pub const ALL: [Core; 3] = [Core::Basic, Core::Large, Core::Fusion];

    /// Power the core supplies to the modules that draw it. The basic core runs a vectored
    /// engine and one pair of vectored jets, or both pairs without the engine.
    pub fn power_budget(self) -> u32 {
        match self {
            Core::Basic => 9,
            Core::Large => 18,
            Core::Fusion => 24,
        }
    }

    /// Most segments the spine may have, fore and aft together: the size cap that keeps
    /// ships able to pass rock gaps and dock.
    pub fn max_segments(self) -> usize {
        match self {
            Core::Basic | Core::Large | Core::Fusion => 4,
        }
    }
}

/// A kind of module. On a player's ship each is the free ship's or their own
/// ([`OwnParts`](crate::loadout::OwnParts)): an own one comes out of the stash, and is lost with the
/// ship or comes back when it extracts (`docs/PLAN.md` §11.4).
#[derive(
    Reflect, Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
pub enum Module {
    Bow(Bow),
    Core(Core),
    Frame,
    CargoPod,
    Stern,
    Engine(Engine),
    Jets(Jets),
}

impl Module {
    pub const ALL: [Module; 17] = [
        Module::Bow(Bow::Basic),
        Module::Bow(Bow::Ram),
        Module::Bow(Bow::Scanner),
        Module::Bow(Bow::Salvage),
        Module::Core(Core::Basic),
        Module::Core(Core::Large),
        Module::Core(Core::Fusion),
        Module::Frame,
        Module::CargoPod,
        Module::Stern,
        Module::Engine(Engine::Small),
        Module::Engine(Engine::Large),
        Module::Engine(Engine::Double),
        Module::Engine(Engine::Vectored),
        Module::Jets(Jets::Basic),
        Module::Jets(Jets::Strong),
        Module::Jets(Jets::Vectored),
    ];

    /// Whether it breaks on its own in a match (`docs/PLAN.md` §3.3), so that it has a
    /// condition; the others only count towards the ship's end.
    pub fn can_break(self) -> bool {
        match self {
            Module::Engine(_) | Module::Jets(_) | Module::CargoPod => true,
            Module::Bow(_) | Module::Core(_) | Module::Frame | Module::Stern => false,
        }
    }

    /// Power it draws from the core: only special modules draw any.
    pub fn power(self) -> u32 {
        match self {
            Module::Engine(engine) => engine.power(),
            Module::Jets(jets) => jets.power(),
            Module::Bow(_) | Module::Core(_) | Module::Frame | Module::CargoPod | Module::Stern => {
                0
            }
        }
    }
}

/// A section of the spine between the bow and the stern, besides the core.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Segment {
    /// Lengthens the ship and carries an engine connector on each flank, facing aft.
    Frame {
        left: Option<Engine>,
        right: Option<Engine>,
    },
    /// A segment with a hold: more cargo makes a longer ship.
    CargoPod,
}

impl Segment {
    pub fn module(&self) -> Module {
        match self {
            Segment::Frame { .. } => Module::Frame,
            Segment::CargoPod => Module::CargoPod,
        }
    }

    /// A frame segment with the same engine (or none) on both flanks.
    pub fn frame(engines: Option<Engine>) -> Self {
        Segment::Frame {
            left: engines,
            right: engines,
        }
    }
}

/// The aft end of the spine, with one engine connector in the middle and a jet mount.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Stern {
    pub engine: Option<Engine>,
    /// See [`Spine::bow_jets`].
    #[serde(default)]
    pub jets: Jets,
}

#[derive(
    Reflect, Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
pub enum Engine {
    Small,
    Large,
    /// Two nozzles side by side on one mount: the most thrust a connector can carry.
    Double,
    /// A large engine whose nozzle swivels: it also pushes sideways where it sits, so it
    /// turns the ship (most from the stern) and strafes. Premium: costly, and the only engine that
    /// draws power.
    Vectored,
}

impl Engine {
    pub const ALL: [Engine; 4] = [
        Engine::Small,
        Engine::Large,
        Engine::Double,
        Engine::Vectored,
    ];

    /// Power it draws from the core.
    pub fn power(self) -> u32 {
        match self {
            Engine::Small | Engine::Large | Engine::Double => 0,
            Engine::Vectored => 6,
        }
    }
}

/// Why a [`Spine`] isn't a valid [`Fitting`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum FittingError {
    #[error("the modules draw {draw} power, the core supplies {budget}")]
    OverPowerBudget { draw: u32, budget: u32 },
    #[error("{segments} segments, the core allows {max}")]
    TooLong { segments: usize, max: usize },
    #[error("no engine")]
    NoEngine,
}

/// A checked [`Spine`]: what a ship is built from. Fixed for a ship's life, so it is
/// replicated once and every side builds the ship's physics from it (`ship::build_ship`).
#[derive(Component, Reflect, Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[reflect(Component)]
#[serde(try_from = "Spine", into = "Spine")]
pub struct Fitting {
    spine: Spine,
}

impl Spine {
    /// Every engine fitted.
    pub fn engines(&self) -> impl Iterator<Item = Engine> + '_ {
        let flanks = self
            .fore
            .iter()
            .chain(&self.aft)
            .flat_map(|segment| match *segment {
                Segment::Frame { left, right } => [left, right],
                Segment::CargoPod => [None, None],
            });
        flanks.chain([self.stern.engine]).flatten()
    }

    /// Every module, bow to stern, one entry each.
    pub fn modules(&self) -> Vec<Module> {
        let segment_modules = |segment: &Segment| {
            let flanks = match *segment {
                Segment::Frame { left, right } => [left, right],
                Segment::CargoPod => [None, None],
            };
            [segment.module()]
                .into_iter()
                .chain(flanks.into_iter().flatten().map(Module::Engine))
        };
        let mut modules = vec![Module::Bow(self.bow), Module::Jets(self.bow_jets)];
        modules.extend(self.fore.iter().flat_map(segment_modules));
        modules.push(Module::Core(self.core));
        modules.extend(self.aft.iter().flat_map(segment_modules));
        modules.extend([Module::Stern, Module::Jets(self.stern.jets)]);
        modules.extend(self.stern.engine.map(Module::Engine));
        modules
    }

    /// The modules that can break, in the order of
    /// [`ShipStats::breakable_parts`](crate::ship_stats::ShipStats::breakable_parts): engines
    /// and cargo pods front to back, then the bow's jets and the stern's.
    pub fn breakable_modules(&self) -> Vec<Module> {
        let (jets, mut modules): (Vec<Module>, Vec<Module>) = self
            .modules()
            .into_iter()
            .filter(|module| module.can_break())
            .partition(|module| matches!(module, Module::Jets(_)));
        modules.extend(jets);
        modules
    }

    /// Power the modules draw from the core.
    pub fn power_draw(&self) -> u32 {
        self.modules().into_iter().map(Module::power).sum()
    }

    /// Segments fore and aft together.
    pub fn segment_count(&self) -> usize {
        self.fore.len() + self.aft.len()
    }
}

impl Fitting {
    pub fn new(spine: Spine) -> Result<Self, FittingError> {
        if spine.engines().next().is_none() {
            return Err(FittingError::NoEngine);
        }
        let draw = spine.power_draw();
        let budget = spine.core.power_budget();
        if draw > budget {
            return Err(FittingError::OverPowerBudget { draw, budget });
        }
        let segments = spine.segment_count();
        let max = spine.core.max_segments();
        if segments > max {
            return Err(FittingError::TooLong { segments, max });
        }
        Ok(Self { spine })
    }

    pub fn spine(&self) -> &Spine {
        &self.spine
    }
}

impl TryFrom<Spine> for Fitting {
    type Error = FittingError;

    fn try_from(spine: Spine) -> Result<Self, Self::Error> {
        Self::new(spine)
    }
}

impl From<Fitting> for Spine {
    fn from(fitting: Fitting) -> Self {
        fitting.spine
    }
}

/// The medium stock fitting.
impl Default for Fitting {
    fn default() -> Self {
        StockFitting::default().fitting()
    }
}

/// The fittings every player can fly for free, until the base station builds others
/// (`docs/PLAN.md` §11.7).
#[derive(Reflect, Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum StockFitting {
    /// Bow, core and a large engine: short, light, quick to turn, a small hold.
    Light,
    /// The light one with a cargo pod.
    #[default]
    Medium,
    /// Twice as long: two cargo pods between frames, small engines on the front frame's
    /// flanks. Slow to turn, a big hold.
    Heavy,
}

impl StockFitting {
    pub const ALL: [StockFitting; 3] = [
        StockFitting::Light,
        StockFitting::Medium,
        StockFitting::Heavy,
    ];

    pub fn fitting(self) -> Fitting {
        let stern = Stern {
            engine: Some(Engine::Large),
            jets: Jets::Basic,
        };
        let spine = match self {
            StockFitting::Light => Spine {
                bow: Bow::Basic,
                bow_jets: Jets::Basic,
                fore: vec![],
                core: Core::Basic,
                aft: vec![],
                stern,
            },
            StockFitting::Medium => Spine {
                bow: Bow::Basic,
                bow_jets: Jets::Basic,
                fore: vec![],
                core: Core::Basic,
                aft: vec![Segment::CargoPod],
                stern,
            },
            StockFitting::Heavy => Spine {
                bow: Bow::Basic,
                bow_jets: Jets::Basic,
                fore: vec![Segment::frame(Some(Engine::Small))],
                core: Core::Basic,
                aft: vec![Segment::CargoPod, Segment::CargoPod, Segment::frame(None)],
                stern,
            },
        };
        Fitting::new(spine).expect("the stock fittings are valid")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spine(fore: Vec<Segment>, aft: Vec<Segment>, stern: Option<Engine>) -> Spine {
        Spine {
            bow: Bow::Basic,
            bow_jets: Jets::Basic,
            fore,
            core: Core::Basic,
            aft,
            stern: Stern {
                engine: stern,
                jets: Jets::Basic,
            },
        }
    }

    #[test]
    fn stock_fittings_are_valid() {
        for stock in StockFitting::ALL {
            stock.fitting();
        }
    }

    /// Regular modules draw no power: the basic core flies a ship full of double engines.
    #[test]
    fn only_vectored_modules_draw_power() {
        for module in Module::ALL {
            let vectored = matches!(
                module,
                Module::Engine(Engine::Vectored) | Module::Jets(Jets::Vectored)
            );
            assert_eq!(module.power() > 0, vectored, "{module:?}");
        }
        let double = Some(Engine::Double);
        let mut spine = spine(
            vec![Segment::frame(double); 2],
            vec![Segment::frame(double); 2],
            double,
        );
        spine.bow_jets = Jets::Strong;
        spine.stern.jets = Jets::Strong;
        assert_eq!(spine.power_draw(), 0);
        assert!(Fitting::new(spine).is_ok());
    }

    #[test]
    fn a_spine_longer_than_the_core_allows_is_rejected() {
        let result = Fitting::new(spine(
            vec![Segment::CargoPod, Segment::CargoPod],
            vec![Segment::CargoPod, Segment::CargoPod, Segment::frame(None)],
            Some(Engine::Small),
        ));
        assert_eq!(
            result,
            Err(FittingError::TooLong {
                segments: 5,
                max: 4
            })
        );
    }

    #[test]
    fn a_ship_without_engines_is_rejected() {
        let result = Fitting::new(spine(vec![Segment::frame(None)], vec![], None));
        assert_eq!(result, Err(FittingError::NoEngine));
        // An engine on a flank is enough.
        let flank = Segment::Frame {
            left: Some(Engine::Small),
            right: None,
        };
        assert!(Fitting::new(spine(vec![flank], vec![], None)).is_ok());
    }

    /// The network and the profile files can't smuggle in an invalid fitting.
    #[test]
    fn deserializing_checks_the_fitting() {
        let valid = StockFitting::Heavy.fitting();
        let bytes = postcard::to_allocvec(&valid).unwrap();
        assert_eq!(postcard::from_bytes::<Fitting>(&bytes).unwrap(), valid);

        let invalid = spine(vec![], vec![], None);
        let bytes = postcard::to_allocvec(&invalid).unwrap();
        assert!(postcard::from_bytes::<Fitting>(&bytes).is_err());
    }

    /// Each better core powers a fitting the one below can't.
    #[test]
    fn better_cores_power_more_vectored_modules() {
        let vectored = Some(Engine::Vectored);
        let fitting = |core, flanks, bow_jets, stern_jets| {
            let mut spine = spine(vec![Segment::frame(flanks)], vec![], vectored);
            spine.core = core;
            spine.bow_jets = bow_jets;
            spine.stern.jets = stern_jets;
            Fitting::new(spine)
        };
        let over = |draw, budget| Err(FittingError::OverPowerBudget { draw, budget });
        let (strong, swivel) = (Jets::Strong, Jets::Vectored);

        assert!(fitting(Core::Basic, None, strong, swivel).is_ok());
        // Vectored jets on both mounts too, or vectored engines on the flanks.
        assert_eq!(fitting(Core::Basic, None, swivel, swivel), over(12, 9));
        assert_eq!(fitting(Core::Basic, vectored, strong, strong), over(18, 9));
        assert!(fitting(Core::Large, None, swivel, swivel).is_ok());
        assert!(fitting(Core::Large, vectored, strong, strong).is_ok());
        // Both.
        assert_eq!(fitting(Core::Large, vectored, swivel, swivel), over(24, 18));
        assert!(fitting(Core::Fusion, vectored, swivel, swivel).is_ok());
    }
}
