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
//! The rest is checked once, by [`Fitting::new`]: the engines and jets draw no more power than the
//! core supplies, the spine is no longer than the core allows, and the ship has an engine.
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
}

impl Bow {
    pub const ALL: [Bow; 2] = [Bow::Basic, Bow::Ram];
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
            Jets::Basic => 0,
            Jets::Strong => 1,
            Jets::Vectored => 3,
        }
    }
}

/// The bridge and reactor, one per ship: it sets the power budget and how long the spine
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
    /// More power for more and larger engines, but bigger and heavier.
    Large,
    /// The most power, for a ship full of vectored engines and jets; the biggest and
    /// heaviest core.
    Fusion,
}

impl Core {
    pub const ALL: [Core; 3] = [Core::Basic, Core::Large, Core::Fusion];

    /// Power the core supplies to the modules.
    pub fn power_budget(self) -> u32 {
        match self {
            Core::Basic => 10,
            Core::Large => 16,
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

/// A kind of module. Every module a fitting is built from is owned: it comes out of the
/// stash, and is lost with the ship or comes back when it extracts (`docs/PLAN.md` §11.4).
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
    pub const ALL: [Module; 15] = [
        Module::Bow(Bow::Basic),
        Module::Bow(Bow::Ram),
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
    /// turns the ship (most from the stern) and strafes. Premium: costly and power-hungry.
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
            Engine::Small => 2,
            Engine::Large => 4,
            Engine::Double | Engine::Vectored => 6,
        }
    }
}

/// Why a [`Spine`] isn't a valid [`Fitting`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum FittingError {
    #[error("the engines and jets draw {draw} power, the core supplies {budget}")]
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

    /// Power the engines and jets draw from the core.
    pub fn power_draw(&self) -> u32 {
        self.engines().map(Engine::power).sum::<u32>()
            + self.bow_jets.power()
            + self.stern.jets.power()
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

    #[test]
    fn too_many_engines_for_the_core_are_rejected() {
        let large = Some(Engine::Large);
        let result = Fitting::new(spine(
            vec![Segment::frame(large)],
            vec![],
            Some(Engine::Large),
        ));
        assert_eq!(
            result,
            Err(FittingError::OverPowerBudget {
                draw: 12,
                budget: 10
            })
        );
    }

    /// A large stern engine and large engines on two frames: over the basic core's budget,
    /// within the large core's.
    #[test]
    fn the_large_core_powers_what_the_basic_core_cannot() {
        let large = Some(Engine::Large);
        let basic = spine(
            vec![Segment::frame(large)],
            vec![Segment::frame(large)],
            large,
        );
        assert_eq!(
            Fitting::new(basic.clone()),
            Err(FittingError::OverPowerBudget {
                draw: 20,
                budget: 10
            })
        );
        let mut large_core = basic.clone();
        large_core.core = Core::Large;
        assert_eq!(
            Fitting::new(large_core),
            Err(FittingError::OverPowerBudget {
                draw: 20,
                budget: 16
            })
        );
        // A frame of large and one of small engines: 4 + 8 + 4 = 16.
        let mut large_core = spine(
            vec![Segment::frame(large)],
            vec![Segment::frame(Some(Engine::Small))],
            large,
        );
        assert!(matches!(
            Fitting::new(large_core.clone()),
            Err(FittingError::OverPowerBudget {
                draw: 16,
                budget: 10
            })
        ));
        large_core.core = Core::Large;
        assert!(Fitting::new(large_core).is_ok());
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

    /// Jets draw power too: a fitting full of vectored engines and jets needs the fusion
    /// core.
    #[test]
    fn the_fusion_core_powers_what_the_large_core_cannot() {
        let vectored = Some(Engine::Vectored);
        let mut spine = spine(vec![Segment::frame(Some(Engine::Small))], vec![], vectored);
        spine.bow_jets = Jets::Vectored;
        spine.stern.jets = Jets::Vectored;
        // Small engines 4, vectored engine 6, vectored jets 2 × 3.
        assert_eq!(spine.power_draw(), 16);
        spine.fore = vec![Segment::frame(Some(Engine::Large))];
        spine.core = Core::Large;
        assert_eq!(
            Fitting::new(spine.clone()),
            Err(FittingError::OverPowerBudget {
                draw: 20,
                budget: 16
            })
        );
        spine.core = Core::Fusion;
        assert!(Fitting::new(spine).is_ok());
    }
}
