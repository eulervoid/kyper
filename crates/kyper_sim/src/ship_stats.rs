//! How a ship built from a [`Fitting`] weighs, flies and holds (`docs/PLAN.md` §11.4):
//! [`ShipStats`], laid out from the fitting with the module numbers in [`ModuleConfig`].
//!
//! The modules sit along the ship's `Y` axis (forward is `+Y`), with the core's centre at
//! the ship's origin, where the turret turns. Each is a box, or a wedge when its front
//! is narrower ([`ModuleSpec::nose`]: the bows); together they make the ship's collider, mass, centre of mass and angular
//! inertia. Thrust comes from where the modules with nozzles sit: engines push forwards
//! (and backwards, with their retros), the bow and stern carry manoeuvring jets that push
//! sideways, and the core's gyros turn the ship. A long ship has more inertia for the
//! same torque, so it turns slowly.

use avian2d::prelude::*;
use bevy::prelude::*;

use crate::fitting::{Bow, Core, Engine, Fitting, Module, Segment, Spine};
use crate::geometry::convex_hull;
use crate::ship::ShipConfig;

/// The numbers of one kind of module.
#[derive(Reflect, Debug, Clone, PartialEq)]
pub struct ModuleSpec {
    /// Width (`x`) and length (`y`) in metres.
    pub size: Vec2,
    /// Width of its front end as a share of its width: 1 for a box, less for a wedge.
    pub nose: f32,
    /// kg.
    pub mass: f32,
    /// Thrust (N) of its engines forwards and of its retros backwards.
    pub forward_thrust: f32,
    pub reverse_thrust: f32,
    /// Thrust (N) of its manoeuvring jets to either side.
    pub lateral_thrust: f32,
    /// Torque (N·m) of its gyros.
    pub gyro_torque: f32,
    /// What its hold takes (g, `HoldConfig`).
    pub hold_grams: u32,
}

impl ModuleSpec {
    /// A module with nothing but size and mass.
    fn structure(size: Vec2, mass: f32) -> Self {
        Self {
            size,
            nose: 1.0,
            mass,
            forward_thrust: 0.0,
            reverse_thrust: 0.0,
            lateral_thrust: 0.0,
            gyro_torque: 0.0,
            hold_grams: 0,
        }
    }
}

/// The numbers of every module kind. Editable live in the debug inspector; ships rebuild
/// their stats when it changes.
#[derive(Resource, Reflect, Debug, Clone, PartialEq)]
#[reflect(Resource)]
pub struct ModuleConfig {
    pub basic_bow: ModuleSpec,
    pub ram_bow: ModuleSpec,
    pub basic_core: ModuleSpec,
    pub large_core: ModuleSpec,
    pub frame: ModuleSpec,
    pub cargo_pod: ModuleSpec,
    pub stern: ModuleSpec,
    pub small_engine: ModuleSpec,
    pub large_engine: ModuleSpec,
}

impl Default for ModuleConfig {
    /// Tuned so the medium stock fitting flies like the original ship: 2.4 kg, 60 N
    /// forwards, 30 backwards, 24 sideways, a hold of 1920 g (60 crystals).
    fn default() -> Self {
        Self {
            basic_bow: ModuleSpec {
                nose: 0.4,
                reverse_thrust: 10.0,
                lateral_thrust: 12.0,
                ..ModuleSpec::structure(Vec2::new(1.0, 0.9), 0.4)
            },
            // Armour plate: a blunt, broad nose to ram with, heavy enough to cost the
            // medium fitting a fifth of its acceleration.
            ram_bow: ModuleSpec {
                nose: 0.7,
                reverse_thrust: 10.0,
                lateral_thrust: 12.0,
                ..ModuleSpec::structure(Vec2::new(1.2, 0.9), 1.0)
            },
            basic_core: ModuleSpec {
                gyro_torque: 100.0,
                hold_grams: 960,
                ..ModuleSpec::structure(Vec2::new(1.3, 1.0), 0.8)
            },
            // A bigger reactor: twice the basic core's mass for 1.6 times its power, so
            // it only pays with the engines to use it. Stronger gyros, not enough to
            // make up for its weight.
            large_core: ModuleSpec {
                gyro_torque: 120.0,
                hold_grams: 960,
                ..ModuleSpec::structure(Vec2::new(1.6, 1.3), 1.6)
            },
            frame: ModuleSpec::structure(Vec2::new(0.9, 0.8), 0.5),
            cargo_pod: ModuleSpec {
                hold_grams: 960,
                ..ModuleSpec::structure(Vec2::new(1.5, 0.8), 0.5)
            },
            stern: ModuleSpec {
                lateral_thrust: 12.0,
                ..ModuleSpec::structure(Vec2::new(1.1, 0.5), 0.4)
            },
            small_engine: ModuleSpec {
                forward_thrust: 20.0,
                reverse_thrust: 8.0,
                ..ModuleSpec::structure(Vec2::new(0.35, 0.5), 0.15)
            },
            large_engine: ModuleSpec {
                forward_thrust: 60.0,
                reverse_thrust: 20.0,
                ..ModuleSpec::structure(Vec2::new(0.6, 0.6), 0.3)
            },
        }
    }
}

impl ModuleConfig {
    pub fn spec(&self, module: Module) -> &ModuleSpec {
        match module {
            Module::Bow(Bow::Basic) => &self.basic_bow,
            Module::Bow(Bow::Ram) => &self.ram_bow,
            Module::Core(Core::Basic) => &self.basic_core,
            Module::Core(Core::Large) => &self.large_core,
            Module::Frame => &self.frame,
            Module::CargoPod => &self.cargo_pod,
            Module::Stern => &self.stern,
            Module::Engine(Engine::Small) => &self.small_engine,
            Module::Engine(Engine::Large) => &self.large_engine,
        }
    }
}

/// A module where it sits on the ship.
#[derive(Reflect, Debug, Clone, PartialEq)]
pub struct PlacedModule {
    pub module: Module,
    /// Ship-local, forward is `+Y`.
    pub centre: Vec2,
    /// Width (`x`) and length (`y`).
    pub size: Vec2,
}

impl PlacedModule {
    /// Ship-local outline, convex, counter-clockwise.
    pub fn outline(&self, config: &ModuleConfig) -> Vec<Vec2> {
        let half = self.size / 2.0;
        let front = half.x * config.spec(self.module).nose;
        [
            Vec2::new(front, half.y),
            Vec2::new(-front, half.y),
            Vec2::new(-half.x, -half.y),
            Vec2::new(half.x, -half.y),
        ]
        .map(|corner| self.centre + corner)
        .to_vec()
    }
}

/// Thrust in one direction: the force (N), and the torque (N·m, counter-clockwise) it
/// turns the ship with, from where the nozzles sit relative to the centre of mass.
#[derive(Reflect, Debug, Default, Clone, Copy, PartialEq)]
pub struct DirectionalThrust {
    pub force: f32,
    pub torque: f32,
}

/// How a ship built from a [`Fitting`] weighs, flies and holds. Derived on every side when
/// the fitting arrives (`ship::build_ship`), so it isn't networked.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
#[reflect(Component)]
pub struct ShipStats {
    /// Bow first, then front to back; engines after the section they sit on.
    pub modules: Vec<PlacedModule>,
    /// kg, with an empty hold.
    pub mass: f32,
    /// Ship-local.
    pub center_of_mass: Vec2,
    /// kg·m², about the centre of mass, with an empty hold.
    pub angular_inertia: f32,
    /// Ship-local `+Y`, `-Y` and `+X` (pushing towards `-X` turns the other way).
    pub forward: DirectionalThrust,
    pub reverse: DirectionalThrust,
    pub strafe: DirectionalThrust,
    /// Most torque (N·m) the ship turns itself with: its gyros, and its manoeuvring jets
    /// fore and aft of the centre of mass pushing opposite ways.
    pub turn_torque: f32,
    /// What its hold takes (g, `HoldConfig`).
    pub hold_capacity_grams: u32,
}

impl ShipStats {
    pub fn new(fitting: &Fitting, config: &ModuleConfig) -> Self {
        Self::of_spine(fitting.spine(), config)
    }

    /// The stats of a spine that may not be a valid [`Fitting`] yet: what the base station
    /// shows while a ship is being fitted.
    pub fn of_spine(spine: &Spine, config: &ModuleConfig) -> Self {
        let modules = lay_out(spine, config);
        let specs: Vec<&ModuleSpec> = modules
            .iter()
            .map(|placed| config.spec(placed.module))
            .collect();
        let mass: f32 = specs.iter().map(|spec| spec.mass).sum();
        let center_of_mass = modules
            .iter()
            .zip(&specs)
            .map(|(placed, spec)| placed.centre * spec.mass)
            .sum::<Vec2>()
            / mass;
        let mut stats = Self {
            modules: Vec::new(),
            mass,
            center_of_mass,
            angular_inertia: 0.0,
            forward: DirectionalThrust::default(),
            reverse: DirectionalThrust::default(),
            strafe: DirectionalThrust::default(),
            turn_torque: 0.0,
            hold_capacity_grams: 0,
        };
        for (placed, spec) in modules.iter().zip(&specs) {
            // From the centre of mass to where the module's nozzles push.
            let lever = placed.centre - center_of_mass;
            stats.angular_inertia +=
                spec.mass * (placed.size.length_squared() / 12.0 + lever.length_squared());
            stats.forward.force += spec.forward_thrust;
            stats.forward.torque += lever.perp_dot(Vec2::Y * spec.forward_thrust);
            stats.reverse.force += spec.reverse_thrust;
            stats.reverse.torque += lever.perp_dot(Vec2::NEG_Y * spec.reverse_thrust);
            stats.strafe.force += spec.lateral_thrust;
            stats.strafe.torque += lever.perp_dot(Vec2::X * spec.lateral_thrust);
            stats.turn_torque += spec.gyro_torque + spec.lateral_thrust * lever.y.abs();
            stats.hold_capacity_grams += spec.hold_grams;
        }
        stats.modules = modules;
        stats
    }

    /// Acceleration (m/s²) of its forward thrust, with an empty hold.
    pub fn acceleration(&self) -> f32 {
        self.forward.force / self.mass
    }

    /// The fastest it turns (rad/s), with an empty hold.
    pub fn top_turn_rate(&self, config: &ShipConfig) -> f32 {
        config.top_turn_rate(self.turn_torque / self.angular_inertia)
    }

    /// The bow's kind and where it sits.
    pub fn bow(&self) -> Option<(Bow, &PlacedModule)> {
        self.modules.iter().find_map(|placed| match placed.module {
            Module::Bow(bow) => Some((bow, placed)),
            Module::Core(_)
            | Module::Frame
            | Module::CargoPod
            | Module::Stern
            | Module::Engine(_) => None,
        })
    }

    /// One box (or wedge) per module.
    pub fn collider(&self, config: &ModuleConfig) -> Collider {
        Collider::compound(
            self.modules
                .iter()
                .map(|placed| {
                    let outline = placed.outline(config);
                    let shape = Collider::convex_hull(&outline)
                        .expect("a module outline is a valid polygon");
                    (Position::default(), Rotation::default(), shape)
                })
                .collect(),
        )
    }

    /// The convex hull round all modules, counter-clockwise.
    pub fn outline(&self, config: &ModuleConfig) -> Vec<Vec2> {
        let corners: Vec<Vec2> = self
            .modules
            .iter()
            .flat_map(|placed| placed.outline(config))
            .collect();
        convex_hull(&corners)
    }

    /// The smallest ship-local rectangle round all modules, as its min and max corners.
    pub fn bounds(&self) -> Rect {
        self.modules
            .iter()
            .map(|placed| Rect::from_center_size(placed.centre, placed.size))
            .reduce(|bounds, rect| bounds.union(rect))
            .unwrap_or_default()
    }
}

/// Where each module of `spine` sits: along `Y` with the core's centre at the origin, flank
/// engines beside their frames, the stern's engine behind it.
fn lay_out(spine: &Spine, config: &ModuleConfig) -> Vec<PlacedModule> {
    let mut modules = Vec::new();
    let mut place = |module: Module, centre: Vec2| {
        let size = config.spec(module).size;
        modules.push(PlacedModule {
            module,
            centre,
            size,
        });
    };
    let core = Module::Core(spine.core);
    let core_length = config.spec(core).size.y;

    // Forwards from the core: the fore segments in reverse, then the bow.
    let mut front = core_length / 2.0;
    let mut fore = Vec::new();
    for segment in spine.fore.iter().rev() {
        let length = config.spec(segment.module()).size.y;
        fore.push((segment, front + length / 2.0));
        front += length;
    }
    let bow = Module::Bow(spine.bow);
    place(bow, Vec2::new(0.0, front + config.spec(bow).size.y / 2.0));
    for &(segment, y) in fore.iter().rev() {
        place_segment(&mut place, config, segment, y);
    }
    place(core, Vec2::ZERO);

    // Backwards from the core: the aft segments, then the stern and its engine.
    let mut back = -core_length / 2.0;
    for segment in &spine.aft {
        let length = config.spec(segment.module()).size.y;
        place_segment(&mut place, config, segment, back - length / 2.0);
        back -= length;
    }
    let stern_y = back - config.stern.size.y / 2.0;
    place(Module::Stern, Vec2::new(0.0, stern_y));
    back -= config.stern.size.y;
    if let Some(engine) = spine.stern.engine {
        let length = config.spec(Module::Engine(engine)).size.y;
        place(Module::Engine(engine), Vec2::new(0.0, back - length / 2.0));
    }
    modules
}

/// A segment centred at `y`, with the engines on its flanks.
fn place_segment(
    place: &mut impl FnMut(Module, Vec2),
    config: &ModuleConfig,
    segment: &Segment,
    y: f32,
) {
    let module = segment.module();
    place(module, Vec2::new(0.0, y));
    if let Segment::Frame { left, right } = *segment {
        let flank = config.spec(module).size.x / 2.0;
        for (engine, side) in [(left, -1.0), (right, 1.0)] {
            if let Some(engine) = engine {
                let width = config.spec(Module::Engine(engine)).size.x;
                place(
                    Module::Engine(engine),
                    Vec2::new(side * (flank + width / 2.0), y),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fitting::{Spine, Stern, StockFitting};

    fn stats(stock: StockFitting) -> ShipStats {
        ShipStats::new(&stock.fitting(), &ModuleConfig::default())
    }

    #[test]
    fn the_medium_stock_fitting_flies_like_the_original_ship() {
        let medium = stats(StockFitting::Medium);
        assert!((medium.mass - 2.4).abs() < 1e-4, "{}", medium.mass);
        assert_eq!(medium.forward.force, 60.0);
        assert_eq!(medium.reverse.force, 30.0);
        assert_eq!(medium.strafe.force, 24.0);
        assert_eq!(medium.hold_capacity_grams, 1920);
        // Symmetric: thrusting forwards or backwards doesn't turn it.
        assert!(medium.forward.torque.abs() < 1e-4);
        assert!(medium.reverse.torque.abs() < 1e-4);
    }

    #[test]
    fn modules_join_end_to_end() {
        let heavy = stats(StockFitting::Heavy);
        let spine: Vec<&PlacedModule> = heavy
            .modules
            .iter()
            .filter(|placed| placed.centre.x == 0.0)
            .collect();
        for pair in spine.windows(2) {
            let gap = (pair[0].centre.y - pair[0].size.y / 2.0)
                - (pair[1].centre.y + pair[1].size.y / 2.0);
            assert!(gap.abs() < 1e-4, "{:?} and {:?}", pair[0], pair[1]);
        }
        let core = heavy
            .modules
            .iter()
            .find(|placed| matches!(placed.module, Module::Core(_)))
            .unwrap();
        assert_eq!(core.centre, Vec2::ZERO);
        let length = heavy.bounds().height();
        let medium_length = stats(StockFitting::Medium).bounds().height();
        assert!(length > 1.5 * medium_length, "{length} vs {medium_length}");
    }

    #[test]
    fn longer_ships_have_more_inertia_for_their_turning_torque() {
        let [light, medium, heavy] = StockFitting::ALL.map(stats);
        let turn = |stats: &ShipStats| stats.turn_torque / stats.angular_inertia;
        assert!(
            turn(&light) > turn(&medium) && turn(&medium) > 3.0 * turn(&heavy),
            "{} {} {}",
            turn(&light),
            turn(&medium),
            turn(&heavy)
        );
    }

    #[test]
    fn an_engine_on_one_flank_turns_the_ship() {
        let spine = Spine {
            bow: Bow::Basic,
            fore: vec![Segment::Frame {
                left: None,
                right: Some(Engine::Small),
            }],
            core: Core::Basic,
            aft: vec![],
            stern: Stern {
                engine: Some(Engine::Large),
            },
        };
        let stats = ShipStats::new(&Fitting::new(spine).unwrap(), &ModuleConfig::default());
        assert_eq!(stats.forward.force, 80.0);
        // Pushing forwards on the right flank turns the nose left (counter-clockwise)...
        assert!(stats.forward.torque > 1.0, "{}", stats.forward.torque);
        // ...and the centre of mass moves towards it.
        assert!(stats.center_of_mass.x > 0.0);
    }

    #[test]
    fn a_ram_bow_is_heavier_and_slower() {
        let basic = StockFitting::Medium.fitting().spine().clone();
        let ram = Spine {
            bow: Bow::Ram,
            ..basic.clone()
        };
        let config = ModuleConfig::default();
        let [basic, ram] = [basic, ram].map(|spine| ShipStats::of_spine(&spine, &config));
        assert!(
            ram.mass > basic.mass + 0.5,
            "{} vs {}",
            ram.mass,
            basic.mass
        );
        assert!(ram.acceleration() < 0.85 * basic.acceleration());
        let turn = |stats: &ShipStats| stats.turn_torque / stats.angular_inertia;
        assert!(
            turn(&ram) < 0.85 * turn(&basic),
            "{} vs {}",
            turn(&ram),
            turn(&basic)
        );
        // The same thrust and hold: only the weight and the shape change.
        assert_eq!(ram.forward, basic.forward);
        assert_eq!(ram.hold_capacity_grams, basic.hold_capacity_grams);
        assert_eq!(ram.bow().map(|(bow, _)| bow), Some(Bow::Ram));
    }

    /// The large core alone makes a ship heavier and slower; only the engines its power
    /// allows make up for it.
    #[test]
    fn a_large_core_is_heavier_and_slower() {
        let basic = StockFitting::Medium.fitting().spine().clone();
        let large = Spine {
            core: Core::Large,
            ..basic.clone()
        };
        let config = ModuleConfig::default();
        let [basic, large] = [basic, large].map(|spine| ShipStats::of_spine(&spine, &config));
        assert!(
            large.mass > basic.mass + 0.5,
            "{} vs {}",
            large.mass,
            basic.mass
        );
        assert!(large.acceleration() < 0.8 * basic.acceleration());
        let turn = |stats: &ShipStats| stats.turn_torque / stats.angular_inertia;
        assert!(
            turn(&large) < turn(&basic),
            "{} vs {}",
            turn(&large),
            turn(&basic)
        );
        assert_eq!(large.forward, basic.forward);
    }
}
