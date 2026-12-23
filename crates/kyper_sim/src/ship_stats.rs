//! How a ship built from a [`Fitting`] weighs, flies and holds (`docs/PLAN.md` §11.4):
//! [`ShipStats`], laid out from the fitting with the module numbers in [`ModuleConfig`].
//!
//! The modules sit along the ship's `Y` axis (forward is `+Y`), with the core's centre at
//! the ship's origin, where the turret turns. Each is a box, or a wedge when its front
//! is narrower ([`ModuleSpec::nose`]: the bows); together they make the ship's collider, mass, centre of mass and angular
//! inertia. Thrust comes from where the modules with nozzles sit: engines push forwards
//! (and backwards, with their retros; a vectored engine sideways too), the jets on the
//! bow's and the stern's jet mounts push sideways, and the core's gyros turn the ship. A long ship has more inertia for the
//! same torque, so it turns slowly.

use avian2d::prelude::*;
use bevy::prelude::*;

use crate::fitting::{Bow, Core, Engine, Fitting, Jets, Module, Segment, Spine};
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
    /// Thrust (N) to either side: of manoeuvring jets, or of an engine's swivelling nozzle.
    pub lateral_thrust: f32,
    pub main_nozzles: MainNozzles,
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
            main_nozzles: MainNozzles::None,
            gyro_torque: 0.0,
            hold_grams: 0,
        }
    }
}

/// The nozzles at a module's back that push the ship forwards. `flame` is the size of each
/// one's flame, in multiples of [`FLAME_LENGTH`] and [`FLAME_WIDTH`].
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub enum MainNozzles {
    None,
    Single {
        flame: f32,
    },
    /// Side by side, each `offset` (m) from the module's middle.
    Double {
        flame: f32,
        offset: f32,
    },
}

impl MainNozzles {
    /// The size of each nozzle's flame.
    pub fn flame(self) -> f32 {
        match self {
            MainNozzles::None => 0.0,
            MainNozzles::Single { flame } | MainNozzles::Double { flame, .. } => flame,
        }
    }

    /// How far (m) each nozzle sits right of the module's middle.
    pub fn offsets(self) -> Vec<f32> {
        match self {
            MainNozzles::None => vec![],
            MainNozzles::Single { .. } => vec![0.0],
            MainNozzles::Double { offset, .. } => vec![-offset, offset],
        }
    }
}

/// Length and width at its base (m) of a flame of size 1 at full fire.
pub const FLAME_LENGTH: f32 = 1.6;
pub const FLAME_WIDTH: f32 = 0.38;
/// How much longer a flame flickers at most, as a share of its length.
pub const FLAME_FLICKER: f32 = 0.2;

/// How far (rad) a nozzle swings that turns `off_axis` of its `thrust` (N) aside: the angle
/// whose sine is that share. 0 for a fixed nozzle.
pub fn nozzle_swing(off_axis: f32, thrust: f32) -> f32 {
    (off_axis / thrust.max(1e-6)).clamp(0.0, 1.0).asin()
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
    pub fusion_core: ModuleSpec,
    pub frame: ModuleSpec,
    pub cargo_pod: ModuleSpec,
    pub stern: ModuleSpec,
    pub small_engine: ModuleSpec,
    pub large_engine: ModuleSpec,
    pub double_engine: ModuleSpec,
    pub vectored_engine: ModuleSpec,
    /// Jets sit on their mount's flanks: their size is only what a pickup of them shows.
    pub basic_jets: ModuleSpec,
    pub strong_jets: ModuleSpec,
    pub vectored_jets: ModuleSpec,
}

impl Default for ModuleConfig {
    /// Tuned so the medium stock fitting flies like the original ship: 2.4 kg, 60 N
    /// forwards, 30 backwards, 24 sideways, a hold of 4800 g (150 crystals).
    fn default() -> Self {
        Self {
            basic_bow: ModuleSpec {
                nose: 0.4,
                reverse_thrust: 10.0,
                ..ModuleSpec::structure(Vec2::new(1.0, 0.9), 0.32)
            },
            // Armour plate: a blunt, broad nose to ram with, heavy enough to cost the
            // medium fitting a fifth of its acceleration.
            ram_bow: ModuleSpec {
                nose: 0.7,
                reverse_thrust: 10.0,
                ..ModuleSpec::structure(Vec2::new(1.2, 0.9), 0.92)
            },
            basic_core: ModuleSpec {
                gyro_torque: 100.0,
                hold_grams: 3200,
                ..ModuleSpec::structure(Vec2::new(1.3, 1.0), 0.8)
            },
            // A bigger reactor: twice the basic core's mass for 1.6 times its power, so
            // it only pays with the engines to use it. Stronger gyros, not enough to
            // make up for its weight.
            large_core: ModuleSpec {
                gyro_torque: 120.0,
                hold_grams: 3200,
                ..ModuleSpec::structure(Vec2::new(1.6, 1.3), 1.6)
            },
            // The most power (24), for the heaviest core yet: worth it only on a ship
            // whose engines and jets use it.
            fusion_core: ModuleSpec {
                gyro_torque: 150.0,
                hold_grams: 3200,
                ..ModuleSpec::structure(Vec2::new(1.8, 1.5), 2.4)
            },
            frame: ModuleSpec::structure(Vec2::new(0.9, 0.8), 0.5),
            cargo_pod: ModuleSpec {
                hold_grams: 1600,
                ..ModuleSpec::structure(Vec2::new(1.5, 0.8), 0.5)
            },
            stern: ModuleSpec::structure(Vec2::new(1.1, 0.5), 0.32),
            small_engine: ModuleSpec {
                forward_thrust: 20.0,
                reverse_thrust: 8.0,
                main_nozzles: MainNozzles::Single { flame: 0.6 },
                ..ModuleSpec::structure(Vec2::new(0.35, 0.5), 0.15)
            },
            large_engine: ModuleSpec {
                forward_thrust: 60.0,
                reverse_thrust: 20.0,
                main_nozzles: MainNozzles::Single { flame: 1.0 },
                ..ModuleSpec::structure(Vec2::new(0.6, 0.6), 0.3)
            },
            // Half as much thrust again as the large engine on one connector, at the same
            // thrust per power. It pays in weight and width.
            double_engine: ModuleSpec {
                forward_thrust: 90.0,
                reverse_thrust: 30.0,
                main_nozzles: MainNozzles::Double {
                    flame: 0.8,
                    offset: 0.21,
                },
                ..ModuleSpec::structure(Vec2::new(0.9, 0.65), 0.5)
            },
            // A large engine on a gimbal: its nozzle swings about 40°, so it pushes
            // sideways with `sin 40° ×` its thrust. The gimbal makes it longer and heavier.
            vectored_engine: ModuleSpec {
                forward_thrust: 60.0,
                reverse_thrust: 20.0,
                lateral_thrust: 38.0,
                main_nozzles: MainNozzles::Single { flame: 1.0 },
                ..ModuleSpec::structure(Vec2::new(0.6, 0.75), 0.4)
            },
            basic_jets: ModuleSpec {
                lateral_thrust: 12.0,
                ..ModuleSpec::structure(Vec2::new(0.3, 0.25), 0.08)
            },
            strong_jets: ModuleSpec {
                lateral_thrust: 30.0,
                ..ModuleSpec::structure(Vec2::new(0.4, 0.3), 0.15)
            },
            // Jets on gimbals, swinging about 45°: as strong sideways as strong jets
            // nearly, and they add `sin 45° ×` their thrust forwards and backwards.
            vectored_jets: ModuleSpec {
                forward_thrust: 18.0,
                reverse_thrust: 18.0,
                lateral_thrust: 26.0,
                ..ModuleSpec::structure(Vec2::new(0.4, 0.35), 0.2)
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
            Module::Core(Core::Fusion) => &self.fusion_core,
            Module::Frame => &self.frame,
            Module::CargoPod => &self.cargo_pod,
            Module::Stern => &self.stern,
            Module::Engine(Engine::Small) => &self.small_engine,
            Module::Engine(Engine::Large) => &self.large_engine,
            Module::Engine(Engine::Double) => &self.double_engine,
            Module::Engine(Engine::Vectored) => &self.vectored_engine,
            Module::Jets(Jets::Basic) => &self.basic_jets,
            Module::Jets(Jets::Strong) => &self.strong_jets,
            Module::Jets(Jets::Vectored) => &self.vectored_jets,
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

/// The wing that carries a flank engine, out from its frame far enough that the engine's
/// flame clears the ship. It weighs nothing of its own: the engine's mass includes it.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct EngineWing {
    /// Ship-local point on the frame's flank, level with the engine.
    pub root: Vec2,
    /// Ship-local centre of the engine.
    pub tip: Vec2,
}

impl EngineWing {
    /// How far (m) its front and back edges lie ahead of the engine's centre, at the root
    /// and at the tip (`engine_wing` in `modules.py`).
    const ROOT_EDGES: [f32; 2] = [0.35, -0.25];
    const TIP_EDGES: [f32; 2] = [0.15, -0.2];

    /// Ship-local outline, convex, counter-clockwise.
    pub fn outline(&self) -> Vec<Vec2> {
        let corners = [(self.root, Self::ROOT_EDGES), (self.tip, Self::TIP_EDGES)]
            .map(|(end, edges)| edges.map(|ahead| end + Vec2::Y * ahead));
        convex_hull(corners.as_flattened())
    }
}

/// A jet mount and the jets on it: a pair, one on each flank of the bow or the stern.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct JetMount {
    pub jets: Jets,
    /// Ship-local centre of the module it sits on; the jets sit on its flanks.
    pub centre: Vec2,
    /// Width (m) of the module it sits on.
    pub width: f32,
}

/// Where a canister clamps onto the hull (`docs/PLAN.md` §6.4): on a flank of a cargo pod, or
/// of a frame without an engine there. The canister hangs lengthwise beside the module.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct CanisterMount {
    /// Ship-local point on the module's flank, level with its centre; its `x` is negative
    /// on the left flank, positive on the right.
    pub flank: Vec2,
}

impl CanisterMount {
    /// Ship-local centre of a canister of `half_size` on it.
    pub fn canister_centre(&self, half_size: Vec2) -> Vec2 {
        self.flank + Vec2::X * self.flank.x.signum() * half_size.x
    }

    /// Ship-local area a canister of `half_size` on it takes, reaching `inset` (m) into the
    /// hull, where hits on the flank land.
    pub fn area(&self, half_size: Vec2, inset: f32) -> Rect {
        let centre = self.canister_centre(half_size);
        let outer = centre + Vec2::new(self.flank.x.signum() * half_size.x, half_size.y);
        let inner = Vec2::new(
            self.flank.x - self.flank.x.signum() * inset,
            centre.y - half_size.y,
        );
        Rect::from_corners(inner, outer)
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
    /// Bow first, then front to back; engines after the section they sit on. The jets
    /// aren't among them: they sit on the bow and the stern ([`Self::jet_mounts`]).
    pub modules: Vec<PlacedModule>,
    /// One per flank engine.
    pub engine_wings: Vec<EngineWing>,
    /// The bow's jets, then the stern's.
    pub jet_mounts: [JetMount; 2],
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
    /// Front to back, the left one first on each module.
    pub canister_mounts: Vec<CanisterMount>,
}

impl ShipStats {
    pub fn new(fitting: &Fitting, config: &ModuleConfig) -> Self {
        Self::of_spine(fitting.spine(), config)
    }

    /// The stats of a spine that may not be a valid [`Fitting`] yet: what the base station
    /// shows while a ship is being fitted.
    pub fn of_spine(spine: &Spine, config: &ModuleConfig) -> Self {
        let (mut modules, canister_mounts) = lay_out(spine, config);
        let engine_wings = spread_flank_engines(&mut modules, config);
        let mount_on = |module: Module, jets: Jets| {
            let host = modules
                .iter()
                .find(|placed| placed.module == module)
                .expect("every spine has a bow and a stern");
            JetMount {
                jets,
                centre: host.centre,
                width: host.size.x,
            }
        };
        let jet_mounts = [
            mount_on(Module::Bow(spine.bow), spine.bow_jets),
            mount_on(Module::Stern, spine.stern.jets),
        ];
        // What weighs and pushes, and where: the modules, and the jets on their mounts
        // (no size of their own: their mass sits on the mount's centre line).
        let parts: Vec<(Vec2, Vec2, &ModuleSpec)> = modules
            .iter()
            .map(|placed| (placed.centre, placed.size, config.spec(placed.module)))
            .chain(jet_mounts.iter().map(|mount| {
                let spec = config.spec(Module::Jets(mount.jets));
                (mount.centre, Vec2::ZERO, spec)
            }))
            .collect();
        let mass: f32 = parts.iter().map(|(_, _, spec)| spec.mass).sum();
        let center_of_mass = parts
            .iter()
            .map(|&(centre, _, spec)| centre * spec.mass)
            .sum::<Vec2>()
            / mass;
        let mut stats = Self {
            modules: Vec::new(),
            engine_wings,
            jet_mounts,
            mass,
            center_of_mass,
            angular_inertia: 0.0,
            forward: DirectionalThrust::default(),
            reverse: DirectionalThrust::default(),
            strafe: DirectionalThrust::default(),
            turn_torque: 0.0,
            hold_capacity_grams: 0,
            canister_mounts,
        };
        for &(centre, size, spec) in &parts {
            // From the centre of mass to where the module's nozzles push.
            let lever = centre - center_of_mass;
            stats.angular_inertia +=
                spec.mass * (size.length_squared() / 12.0 + lever.length_squared());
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
            | Module::Engine(_)
            | Module::Jets(_) => None,
        })
    }

    /// The outline of each module and engine wing, all convex and counter-clockwise.
    pub fn part_outlines(&self, config: &ModuleConfig) -> impl Iterator<Item = Vec<Vec2>> {
        let modules = self.modules.iter().map(|placed| placed.outline(config));
        modules.chain(self.engine_wings.iter().map(EngineWing::outline))
    }

    /// One box (or wedge) per module and engine wing.
    pub fn collider(&self, config: &ModuleConfig) -> Collider {
        Collider::compound(
            self.part_outlines(config)
                .map(|outline| {
                    let shape = Collider::convex_hull(&outline)
                        .expect("a part's outline is a valid polygon");
                    (Position::default(), Rotation::default(), shape)
                })
                .collect(),
        )
    }

    /// The convex hull round all modules, counter-clockwise.
    pub fn outline(&self, config: &ModuleConfig) -> Vec<Vec2> {
        let corners: Vec<Vec2> = self.part_outlines(config).flatten().collect();
        convex_hull(&corners)
    }

    /// How far (m) the hull reaches from the ship's centre, at most: what a ship launches
    /// or drops starts this far out, clear of the hull whichever way it points.
    pub fn hull_reach(&self) -> f32 {
        let bounds = self.bounds();
        bounds.min.length().max(bounds.max.length())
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

/// How far (m) a flank engine's flame keeps from the modules it burns past: room for the
/// jets on the stern's flanks too.
const FLAME_CLEARANCE: f32 = 0.2;

/// Moves each flank engine out from its frame until its flame clears every module behind it,
/// however its nozzle swings, and returns the wings that carry them there. A canister on
/// the hull doesn't count: it comes and goes.
fn spread_flank_engines(modules: &mut [PlacedModule], config: &ModuleConfig) -> Vec<EngineWing> {
    let mut wings = Vec::new();
    // From the back: an engine also clears the ones behind it, where they ended up.
    for index in (0..modules.len()).rev() {
        let engine = modules[index].clone();
        if !matches!(engine.module, Module::Engine(_)) || engine.centre.x == 0.0 {
            continue;
        }
        let side = engine.centre.x.signum();
        let spec = config.spec(engine.module);
        let swing = nozzle_swing(spec.lateral_thrust, spec.forward_thrust);
        let flame = spec.main_nozzles.flame();
        let length = flame * FLAME_LENGTH * (1.0 + FLAME_FLICKER);
        let half_width = flame * FLAME_WIDTH / 2.0;
        // The inner of two nozzles sits this much nearer to the hull.
        let nozzle_offset = spec.main_nozzles.offsets().into_iter().fold(0.0, f32::max);
        let nozzle = engine.centre.y - engine.size.y / 2.0;
        let clear_of = |other: &PlacedModule| {
            // How far behind the nozzle the module starts and ends.
            let front = nozzle - (other.centre.y + other.size.y / 2.0);
            let back = nozzle - (other.centre.y - other.size.y / 2.0);
            if back <= 0.0 || front >= length {
                return None;
            }
            // How far inwards the flame reaches, by its tip or where the module ends.
            let inwards = (length * swing.sin())
                .max(half_width)
                .min(back * swing.tan() + half_width);
            let flank = side * other.centre.x + other.size.x / 2.0;
            Some(flank + inwards + nozzle_offset + FLAME_CLEARANCE)
        };
        let beside_frame = engine.centre.x.abs();
        let reach = modules
            .iter()
            .filter_map(clear_of)
            .fold(beside_frame, f32::max);
        modules[index].centre.x = side * reach;
        wings.push(EngineWing {
            root: Vec2::new(side * (beside_frame - engine.size.x / 2.0), engine.centre.y),
            tip: modules[index].centre,
        });
    }
    wings
}

/// Where each module of `spine` sits: along `Y` with the core's centre at the origin, flank
/// engines right beside their frames, the stern's engine behind it; and its canister mounts.
fn lay_out(spine: &Spine, config: &ModuleConfig) -> (Vec<PlacedModule>, Vec<CanisterMount>) {
    let mut modules = Vec::new();
    let mut mounts = Vec::new();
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
        place_segment(&mut place, &mut mounts, config, segment, y);
    }
    place(core, Vec2::ZERO);

    // Backwards from the core: the aft segments, then the stern and its engine.
    let mut back = -core_length / 2.0;
    for segment in &spine.aft {
        let length = config.spec(segment.module()).size.y;
        place_segment(
            &mut place,
            &mut mounts,
            config,
            segment,
            back - length / 2.0,
        );
        back -= length;
    }
    let stern_y = back - config.stern.size.y / 2.0;
    place(Module::Stern, Vec2::new(0.0, stern_y));
    back -= config.stern.size.y;
    if let Some(engine) = spine.stern.engine {
        let length = config.spec(Module::Engine(engine)).size.y;
        place(Module::Engine(engine), Vec2::new(0.0, back - length / 2.0));
    }
    (modules, mounts)
}

/// A segment centred at `y`, with the engines on its flanks. A cargo pod carries a canister
/// mount on each flank, a frame on each flank without an engine.
fn place_segment(
    place: &mut impl FnMut(Module, Vec2),
    mounts: &mut Vec<CanisterMount>,
    config: &ModuleConfig,
    segment: &Segment,
    y: f32,
) {
    let module = segment.module();
    place(module, Vec2::new(0.0, y));
    let flank = config.spec(module).size.x / 2.0;
    let flanks = match *segment {
        Segment::Frame { left, right } => [left, right],
        Segment::CargoPod => [None, None],
    };
    for (engine, side) in flanks.into_iter().zip([-1.0, 1.0]) {
        match engine {
            Some(engine) => {
                let width = config.spec(Module::Engine(engine)).size.x;
                place(
                    Module::Engine(engine),
                    Vec2::new(side * (flank + width / 2.0), y),
                );
            }
            None => mounts.push(CanisterMount {
                flank: Vec2::new(side * flank, y),
            }),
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
        assert_eq!(medium.hold_capacity_grams, 4800);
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

    /// Flank engines stand on wings, clear of the wider modules behind them, and a vectored
    /// one further out, for its flame swings.
    #[test]
    fn flank_engines_stand_out_as_far_as_their_flames_need() {
        let heavy = StockFitting::Heavy.fitting().spine().clone();
        let reach = |engine: Engine| {
            let spine = Spine {
                fore: vec![Segment::frame(Some(engine))],
                ..heavy.clone()
            };
            let stats = ShipStats::of_spine(&spine, &ModuleConfig::default());
            let [right, left] = stats.engine_wings[..] else {
                panic!("a wing on each flank: {:?}", stats.engine_wings);
            };
            assert_eq!(right.tip * Vec2::new(-1.0, 1.0), left.tip);
            assert!(stats.forward.torque.abs() < 1e-3);
            assert!((stats.bounds().max.x - right.tip.x) > 0.1);
            right.tip.x
        };
        let [small, large, double, vectored] = Engine::ALL.map(reach);
        assert!(
            small > 0.9 && large > small && double > large,
            "{small} {large} {double}"
        );
        assert!(vectored > large + 0.8, "{vectored} vs {large}");
    }

    #[test]
    fn an_engine_on_one_flank_turns_the_ship() {
        let spine = Spine {
            bow: Bow::Basic,
            bow_jets: Jets::Basic,
            fore: vec![Segment::Frame {
                left: None,
                right: Some(Engine::Small),
            }],
            core: Core::Basic,
            aft: vec![],
            stern: Stern {
                engine: Some(Engine::Large),
                jets: Jets::Basic,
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

    /// A double engine at the stern of the medium fitting outweighs its own weight: the ship
    /// accelerates harder than with a large one, and turns no better.
    #[test]
    fn a_double_engine_pushes_hardest() {
        let large = StockFitting::Medium.fitting().spine().clone();
        let mut double = large.clone();
        double.stern.engine = Some(Engine::Double);
        assert!(
            Fitting::new(double.clone()).is_ok(),
            "the basic core powers it"
        );
        let config = ModuleConfig::default();
        let [large, double] = [large, double].map(|spine| ShipStats::of_spine(&spine, &config));
        assert!(double.acceleration() > 1.25 * large.acceleration());
        assert!(double.forward.torque.abs() < 1e-3);
        let turn = |stats: &ShipStats| stats.turn_torque / stats.angular_inertia;
        assert!(turn(&double) < turn(&large));
    }

    /// A vectored engine at the stern pushes as hard as a large one, and adds strafe and
    /// a lot of turning from its long lever, for a little weight.
    #[test]
    fn a_vectored_engine_turns_and_strafes() {
        let large = StockFitting::Heavy.fitting().spine().clone();
        let mut vectored = large.clone();
        vectored.stern.engine = Some(Engine::Vectored);
        let config = ModuleConfig::default();
        let [large, vectored] = [large, vectored].map(|spine| ShipStats::of_spine(&spine, &config));
        assert_eq!(vectored.forward.force, large.forward.force);
        assert!(vectored.strafe.force > 2.0 * large.strafe.force);
        let turn = |stats: &ShipStats| stats.turn_torque / stats.angular_inertia;
        assert!(
            turn(&vectored) > 1.5 * turn(&large),
            "{} vs {}",
            turn(&vectored),
            turn(&large)
        );
    }

    /// Strong jets on both mounts strafe harder and turn quicker; the medium fitting's
    /// basic jets sit on its bow and stern.
    #[test]
    fn strong_jets_turn_and_strafe_harder() {
        let basic = StockFitting::Medium.fitting().spine().clone();
        let mut strong = basic.clone();
        strong.bow_jets = Jets::Strong;
        strong.stern.jets = Jets::Strong;
        let config = ModuleConfig::default();
        let [basic, strong] = [basic, strong].map(|spine| ShipStats::of_spine(&spine, &config));
        assert_eq!(basic.jet_mounts.map(|mount| mount.jets), [Jets::Basic; 2]);
        let [bow, stern] = basic.jet_mounts;
        assert!(bow.centre.y > 0.0 && stern.centre.y < 0.0);
        assert!(strong.strafe.force > 2.0 * basic.strafe.force);
        let turn = |stats: &ShipStats| stats.turn_torque / stats.angular_inertia;
        assert!(
            turn(&strong) > 1.2 * turn(&basic),
            "{} vs {}",
            turn(&strong),
            turn(&basic)
        );
    }

    /// Vectored jets push sideways about as hard as strong ones, and forwards and
    /// backwards too.
    #[test]
    fn vectored_jets_push_every_way() {
        let basic = StockFitting::Medium.fitting().spine().clone();
        let mut vectored = basic.clone();
        vectored.bow_jets = Jets::Vectored;
        vectored.stern.jets = Jets::Vectored;
        let config = ModuleConfig::default();
        let [basic, vectored] = [basic, vectored].map(|spine| ShipStats::of_spine(&spine, &config));
        assert!(vectored.strafe.force > 2.0 * basic.strafe.force);
        assert!(vectored.forward.force > basic.forward.force + 30.0);
        assert!(vectored.reverse.force > basic.reverse.force + 30.0);
        // A jet each side of the bow and the stern: pushing straight doesn't turn it.
        assert!(
            vectored.forward.torque.abs() < 1e-3,
            "{}",
            vectored.forward.torque
        );
    }

    /// The free fitting's cargo pod carries a canister on each flank; the light fitting has
    /// none, and an engine on a frame's flank takes that flank's mount.
    #[test]
    fn cargo_pods_and_bare_frame_flanks_carry_canister_mounts() {
        let [light, medium, heavy] = StockFitting::ALL.map(stats);
        assert_eq!(light.canister_mounts.len(), 0);
        assert_eq!(medium.canister_mounts.len(), 2);
        // Two pods, and the bare frame aft; the fore frame's flanks have engines.
        assert_eq!(heavy.canister_mounts.len(), 6);
        let [left, right] = [medium.canister_mounts[0], medium.canister_mounts[1]];
        assert!(left.flank.x < 0.0 && right.flank.x > 0.0);
        let half_size = Vec2::new(0.45, 0.7);
        let canister = right.canister_centre(half_size);
        assert!((canister.x - (0.75 + 0.45)).abs() < 1e-4, "{canister}");
        // A hit on the pod's flank lands in the mount's area.
        assert!(right.area(half_size, 0.1).contains(right.flank));
    }

    /// The fusion core is the heaviest: on its own it makes a ship slower still.
    #[test]
    fn a_fusion_core_is_heavier_than_a_large_one() {
        let large = Spine {
            core: Core::Large,
            ..StockFitting::Medium.fitting().spine().clone()
        };
        let fusion = Spine {
            core: Core::Fusion,
            ..large.clone()
        };
        let config = ModuleConfig::default();
        let [large, fusion] = [large, fusion].map(|spine| ShipStats::of_spine(&spine, &config));
        assert!(fusion.mass > large.mass + 0.5);
        assert!(fusion.acceleration() < large.acceleration());
    }
}
