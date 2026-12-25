//! Models built in CAD (`tools/cad`, written by its `build.py` into `assets/models`): the
//! ships' turrets (one per weapon), the sentry and the other hazards, the derelicts, the
//! evac transport, the base station, the canister, the mining rig and the items. The ships' modules and the
//! GuardShips' hull are only loaded here, by [`load_module_model`]: `ship_model.rs` and
//! `guards.rs` place them.
//!
//! Each model is merged into one body mesh, whose vertices carry the colour and the finish
//! (metallic, roughness) of their material, lit like everything else, a
//! team-paint mesh the caller colours (the ship's player colour, an item's own), a mesh per lamp that
//! glows in its material colour, fill strips that glow and grow as what they show fills
//! (one per cargo pod of a ship's hold, one per transport container, one in a canister's
//! window), and the torn-open roof of each transport container, shown once it is shot
//! open. They are told apart by their material name, a contract with
//! `tools/cad/kyper_cad/style.py`. Navigation lamps blink; a canister's signal lamps blink
//! by its state; a mining rig's hopper rim glows in its substances' colour and its running lamps
//! chase.
//!
//! A model that fails to load is logged and left undrawn.

use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
};
use kyper_sim::prelude::*;

use crate::assets::AssetFiles;
use crate::canister::MountedCanisterModel;
use crate::lighting::{
    ModelTexture, SceneBuffers, SceneMaterial, SightFog, model_scene_material, scene_material,
};
use crate::render::substance_light;
use crate::sentry::SentryStance;

pub fn plugin(app: &mut App) {
    app.init_resource::<Models>()
        .init_resource::<FillMaterials>()
        .add_systems(Update, (blink_lamps, fill_strips, show_container_breaches));
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Model {
    /// The ship's turrets, one per weapon. Each turns on the ship's centre, mounted
    /// `SHIP_TURRET_SEAT` above the plane.
    MiningLaserTurret,
    CannonTurret,
    ChargeCannonTurret,
    GrenadeLauncherTurret,
    IonCannonTurret,
    SentryBase,
    /// Turns on the sentry's centre, mounted `SENTRY_HEAD_SEAT` above the plane.
    SentryHead,
    Wreck,
    Satellite,
    Transport,
    /// The base station as it starts, behind the base station screen (`base_station/exterior.rs`).
    /// It stands along +Z and turns about it.
    StationOutpost,
    Canister,
    RigBase,
    CompressingRigBase,
    /// Presses from the right, its face at `x = 0`; the left one is the same, turned round.
    CompressingRigJaw,
    /// Spins and plunges from `RIG_BIT_SEAT`, along -Y; ships that drill show it too.
    RigBit,
    /// Turns on the rig's derrick, at `RIG_BEACON_SEAT`.
    RigBeacon,
    /// The canister depot's pylon.
    Depot,
    Synthesizer,
    /// Turns over the synthesizer's core, at `SYNTHESIZER_CORE_AT`.
    SynthesizerRotor,
    /// A drilling ship's clamp arm, in two parts that each lie along +Y from their joint:
    /// the upper arm from the shoulder to the elbow (`CLAMP_UPPER_ARM_LENGTH`), the
    /// forearm from the elbow to where its claw grips (`CLAMP_FOREARM_LENGTH`).
    ClampUpperArm,
    ClampForearm,
    /// A transport's docking arm, in the same two parts (`DOCKING_UPPER_ARM_LENGTH`,
    /// `DOCKING_FOREARM_LENGTH`).
    DockingUpperArm,
    DockingForearm,
    /// The hazards (`tools/cad/kyper_cad/hazards.py`), each round its body's centre. The
    /// lights that show their state are set into them by `render.rs`.
    Mine,
    Seeker,
    Grappler,
    Scavenger,
    /// A canister depot's drone.
    Collector,
    Nest,
    BasicProbe,
    DroneProbe,
    Prospector,
    Decoy,
    /// The Guards' small machines, both built 1 m in size (`guards.rs` scales them).
    GuardScout,
    GuardProbe,
    /// The corner marks round every pickup, and the items without a model in the arena
    /// (`tools/cad/kyper_cad/items.py`).
    PickupBracket,
    ShieldCharge,
    RepairKit,
    Flare,
    Smoke,
    Relic,
    DataCore,
    WarpBeacon,
    Scrap,
    Electronics,
    DroneCore,
    /// In flight too.
    Rocket,
}

/// Where `tools/cad/kyper_cad/modules.py` mounts the turret (`CORE_TOP`), in metres.
pub const SHIP_TURRET_SEAT: f32 = 0.24;
/// Where `tools/cad/kyper_cad/sentry.py` mounts the head (`HEAD_SEAT`), in metres.
pub const SENTRY_HEAD_SEAT: f32 = 0.17;
/// Where `tools/cad/kyper_cad/rig.py` has the bit leave the guide (`BIT_SEAT`), and how
/// long the bit is (`BIT_LENGTH`), in metres.
pub const RIG_BIT_SEAT: f32 = -0.9;
pub const RIG_BIT_LENGTH: f32 = 0.9;
/// Where `tools/cad/kyper_cad/rig.py` has the beacon turn (`BEACON_SEAT`), in metres.
pub const RIG_BEACON_SEAT: Vec3 = Vec3::new(0.0, -0.48, 1.15);
/// The middle of a synthesizer's core (`tools/cad/kyper_cad/synthesizer.py`, `CORE_Y`), at the
/// height its rotor turns (`ROTOR_Z`), in metres.
pub const SYNTHESIZER_CORE_AT: Vec3 = Vec3::new(0.0, 1.05, 0.47);
/// The same of the compressing rig (`tools/cad/kyper_cad/compressing_rig.py`), and the middle of
/// the bed its jaws press on (`PRESS_Y`).
pub const COMPRESSING_RIG_BIT_SEAT: f32 = -1.1;
pub const COMPRESSING_RIG_BEACON_SEAT: Vec3 = Vec3::new(0.0, -0.52, 0.56);
pub const COMPRESSING_RIG_PRESS_AT: Vec2 = Vec2::new(0.0, 0.44);
/// A rig's running lamps per row (`CHASE_LAMPS`), lit in turn, and how long (s) a round of
/// them takes.
const RIG_CHASE_LAMPS: usize = 6;
const RIG_CHASE_SECS: f32 = 0.9;
/// How long `tools/cad/kyper_cad/clamp.py` makes the parts of a clamp arm (`UPPER_LENGTH`,
/// `FOREARM_LENGTH`), in metres.
pub const CLAMP_UPPER_ARM_LENGTH: f32 = 1.15;
pub const CLAMP_FOREARM_LENGTH: f32 = 1.05;

/// How long the parts of a docking arm are, joint to joint (`transport.py`), in metres.
pub const DOCKING_UPPER_ARM_LENGTH: f32 = 2.0;
pub const DOCKING_FOREARM_LENGTH: f32 = 1.9;

impl Model {
    const ALL: [Model; 48] = [
        Model::MiningLaserTurret,
        Model::CannonTurret,
        Model::ChargeCannonTurret,
        Model::GrenadeLauncherTurret,
        Model::IonCannonTurret,
        Model::SentryBase,
        Model::SentryHead,
        Model::Wreck,
        Model::Satellite,
        Model::Transport,
        Model::StationOutpost,
        Model::Canister,
        Model::RigBase,
        Model::CompressingRigBase,
        Model::CompressingRigJaw,
        Model::RigBit,
        Model::RigBeacon,
        Model::Depot,
        Model::Synthesizer,
        Model::SynthesizerRotor,
        Model::ClampUpperArm,
        Model::ClampForearm,
        Model::DockingUpperArm,
        Model::DockingForearm,
        Model::Mine,
        Model::Seeker,
        Model::Grappler,
        Model::Scavenger,
        Model::Collector,
        Model::Nest,
        Model::BasicProbe,
        Model::DroneProbe,
        Model::Prospector,
        Model::Decoy,
        Model::GuardScout,
        Model::GuardProbe,
        Model::PickupBracket,
        Model::ShieldCharge,
        Model::RepairKit,
        Model::Flare,
        Model::Smoke,
        Model::Relic,
        Model::DataCore,
        Model::WarpBeacon,
        Model::Scrap,
        Model::Electronics,
        Model::DroneCore,
        Model::Rocket,
    ];

    fn file_name(self) -> &'static str {
        match self {
            Model::MiningLaserTurret => "mining_laser_turret.glb",
            Model::CannonTurret => "cannon_turret.glb",
            Model::ChargeCannonTurret => "charge_cannon_turret.glb",
            Model::GrenadeLauncherTurret => "grenade_launcher_turret.glb",
            Model::IonCannonTurret => "ion_cannon_turret.glb",
            Model::SentryBase => "sentry_base.glb",
            Model::SentryHead => "sentry_head.glb",
            Model::Wreck => "wreck.glb",
            Model::Satellite => "satellite.glb",
            Model::Transport => "transport.glb",
            Model::StationOutpost => "station_outpost.glb",
            Model::Canister => "canister.glb",
            Model::RigBase => "rig_base.glb",
            Model::CompressingRigBase => "compressing_rig_base.glb",
            Model::CompressingRigJaw => "compressing_rig_jaw.glb",
            Model::RigBit => "rig_bit.glb",
            Model::RigBeacon => "rig_beacon.glb",
            Model::Depot => "depot.glb",
            Model::Synthesizer => "synthesizer.glb",
            Model::SynthesizerRotor => "synthesizer_rotor.glb",
            Model::ClampUpperArm => "clamp_upper_arm.glb",
            Model::ClampForearm => "clamp_forearm.glb",
            Model::DockingUpperArm => "docking_upper_arm.glb",
            Model::DockingForearm => "docking_forearm.glb",
            Model::Mine => "mine.glb",
            Model::Seeker => "seeker.glb",
            Model::Grappler => "grappler.glb",
            Model::Scavenger => "scavenger.glb",
            Model::Collector => "collector.glb",
            Model::Nest => "nest.glb",
            Model::BasicProbe => "probe_basic.glb",
            Model::DroneProbe => "probe_drone.glb",
            Model::Prospector => "prospector.glb",
            Model::Decoy => "decoy.glb",
            Model::GuardScout => "guard_scout.glb",
            Model::GuardProbe => "guard_probe.glb",
            Model::PickupBracket => "pickup_bracket.glb",
            Model::ShieldCharge => "item_shield_charge.glb",
            Model::RepairKit => "item_repair_kit.glb",
            Model::Flare => "item_flare.glb",
            Model::Smoke => "item_smoke.glb",
            Model::Relic => "item_relic.glb",
            Model::DataCore => "item_data_core.glb",
            Model::WarpBeacon => "item_warp_beacon.glb",
            Model::Scrap => "item_scrap.glb",
            Model::Electronics => "item_electronics.glb",
            Model::DroneCore => "item_drone_core.glb",
            Model::Rocket => "item_rocket.glb",
        }
    }

    /// Derelicts and the base station are solid bodies, always visible like rocks; everything else lives in the
    /// plane and fogs like a ship.
    fn sight_fog(self) -> SightFog {
        match self {
            Model::Wreck | Model::Satellite | Model::StationOutpost => SightFog::Unfogged,
            Model::MiningLaserTurret
            | Model::CannonTurret
            | Model::ChargeCannonTurret
            | Model::GrenadeLauncherTurret
            | Model::IonCannonTurret
            | Model::SentryBase
            | Model::SentryHead
            | Model::Transport
            | Model::Canister
            | Model::RigBase
            | Model::CompressingRigBase
            | Model::CompressingRigJaw
            | Model::RigBit
            | Model::RigBeacon
            | Model::Depot
            | Model::Synthesizer
            | Model::SynthesizerRotor
            | Model::ClampUpperArm
            | Model::ClampForearm
            | Model::DockingUpperArm
            | Model::DockingForearm
            | Model::Mine
            | Model::Seeker
            | Model::Grappler
            | Model::Scavenger
            | Model::Collector
            | Model::Nest
            | Model::BasicProbe
            | Model::DroneProbe
            | Model::Prospector
            | Model::Decoy
            | Model::GuardScout
            | Model::GuardProbe
            | Model::PickupBracket
            | Model::ShieldCharge
            | Model::RepairKit
            | Model::Flare
            | Model::Smoke
            | Model::Relic
            | Model::DataCore
            | Model::WarpBeacon
            | Model::Scrap
            | Model::Electronics
            | Model::DroneCore => SightFog::Fogged,
            // Its exhaust lights it up.
            Model::Rocket => SightFog::Covered,
        }
    }

    /// How a lamp blinks on this model. Ships and the transport flash red and green in
    /// turn; the sentry's warning beacon blinks fast; the derelicts' distress beacons are
    /// slow, the satellite's dim and failing. Signal lamps blink as on a loose canister. A
    /// rig's running lamps light in turn, from the back towards the rock.
    fn blink(self, lamp: Lamp) -> Blink {
        let flash = |period, duration, phase, brightness| Blink::Flash {
            period,
            duration,
            phase,
            brightness,
        };
        match (self, lamp) {
            // A rig's lamps glare, so a drilling rig is seen from afar.
            (
                Model::RigBase | Model::CompressingRigBase | Model::Depot | Model::Synthesizer,
                Lamp::Lens | Lamp::Hopper | Lamp::Core,
            ) => Blink::Bright(8.0),
            (
                _,
                Lamp::Glow | Lamp::Lens | Lamp::Window | Lamp::Hopper | Lamp::Press | Lamp::Core,
            ) => Blink::Steady,
            (_, Lamp::Beacon) => Blink::Bright(12.0),
            (_, Lamp::Chase(index)) => {
                let step = RIG_CHASE_SECS / RIG_CHASE_LAMPS as f32;
                flash(RIG_CHASE_SECS, step * 1.5, step * index as f32, 14.0)
            }
            (_, Lamp::Signal) | (Model::Canister, Lamp::NavRed | Lamp::NavGreen) => {
                CanisterSignal::Empty.blink()
            }
            (
                Model::MiningLaserTurret
                | Model::CannonTurret
                | Model::ChargeCannonTurret
                | Model::GrenadeLauncherTurret
                | Model::IonCannonTurret,
                Lamp::NavRed,
            ) => flash(1.0, 0.12, 0.0, 5.0),
            (
                Model::MiningLaserTurret
                | Model::CannonTurret
                | Model::ChargeCannonTurret
                | Model::GrenadeLauncherTurret
                | Model::IonCannonTurret,
                Lamp::NavGreen,
            ) => flash(1.0, 0.12, 0.5, 5.0),
            (Model::SentryBase | Model::SentryHead, Lamp::NavRed | Lamp::NavGreen) => {
                flash(0.8, 0.3, 0.0, 6.0)
            }
            (Model::Transport, Lamp::NavRed) => flash(1.2, 0.18, 0.0, 6.0),
            (Model::Transport, Lamp::NavGreen) => flash(1.2, 0.18, 0.6, 6.0),
            // Slower than any ship's: it goes nowhere.
            (Model::StationOutpost, Lamp::NavRed) => flash(3.0, 0.3, 0.0, 6.0),
            (Model::StationOutpost, Lamp::NavGreen) => flash(3.0, 0.3, 1.5, 6.0),
            (Model::Wreck, Lamp::NavRed | Lamp::NavGreen) => flash(2.4, 0.5, 0.0, 5.0),
            (Model::Satellite, Lamp::NavRed | Lamp::NavGreen) => flash(1.7, 0.12, 0.3, 3.0),
            (
                Model::RigBase
                | Model::CompressingRigBase
                | Model::CompressingRigJaw
                | Model::RigBit
                | Model::RigBeacon
                | Model::Depot
                | Model::Synthesizer
                | Model::SynthesizerRotor
                | Model::ClampUpperArm
                | Model::ClampForearm
                | Model::DockingUpperArm
                | Model::DockingForearm
                | Model::Mine
                | Model::Grappler
                | Model::Scavenger
                | Model::Collector
                | Model::Nest
                | Model::BasicProbe
                | Model::DroneProbe
                | Model::Prospector
                | Model::Decoy
                | Model::GuardScout
                | Model::GuardProbe
                | Model::PickupBracket
                | Model::ShieldCharge
                | Model::RepairKit
                | Model::Flare
                | Model::Smoke
                | Model::Relic
                | Model::DataCore
                | Model::WarpBeacon
                | Model::Scrap
                | Model::Electronics
                | Model::DroneCore
                | Model::Rocket,
                Lamp::NavRed | Lamp::NavGreen,
            ) => flash(1.0, 0.2, 0.0, 5.0),
            // The seeker's eye: a dull, slow blink, so a drifting one doesn't give itself away.
            (Model::Seeker, Lamp::NavRed | Lamp::NavGreen) => flash(2.8, 0.25, 0.0, 2.0),
        }
    }
}

/// What a canister's signal lamps say about it, each with its own look.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CanisterSignal {
    /// Empty: a quick blink, to be found.
    Empty,
    /// Holding substances: in the colour of the most valuable kind it holds, steady for a mined
    /// kind, winking for a compact one.
    Holding(SubstanceKind),
}

impl CanisterSignal {
    const ALL: [CanisterSignal; 6] = [
        CanisterSignal::Empty,
        CanisterSignal::Holding(SubstanceKind::Brack),
        CanisterSignal::Holding(SubstanceKind::Halcene),
        CanisterSignal::Holding(SubstanceKind::Morvane),
        CanisterSignal::Holding(SubstanceKind::Pressed),
        CanisterSignal::Holding(SubstanceKind::Fused),
    ];

    /// Of a canister holding `substances`.
    pub fn of(substances: Substances) -> Self {
        substances
            .best_kind()
            .map_or(CanisterSignal::Empty, CanisterSignal::Holding)
    }

    fn blink(self) -> Blink {
        match self {
            CanisterSignal::Empty => Blink::Flash {
                period: 0.6,
                duration: 0.15,
                phase: 0.0,
                brightness: 6.0,
            },
            CanisterSignal::Holding(
                SubstanceKind::Brack | SubstanceKind::Halcene | SubstanceKind::Morvane,
            ) => Blink::Steady,
            // Mostly on, so that it doesn't pass for an empty one.
            CanisterSignal::Holding(SubstanceKind::Pressed | SubstanceKind::Fused) => {
                Blink::Flash {
                    period: 1.6,
                    duration: 1.3,
                    phase: 0.0,
                    brightness: 2.0 * STEADY_BRIGHTNESS,
                }
            }
        }
    }

    /// Its colour, given the lamp's own.
    fn color(self, lamp: LinearRgba) -> LinearRgba {
        match self {
            CanisterSignal::Empty => lamp,
            CanisterSignal::Holding(kind) => substance_light(kind),
        }
    }
}

/// The turret that shows a weapon.
impl From<WeaponKind> for Model {
    fn from(kind: WeaponKind) -> Self {
        match kind {
            WeaponKind::MiningLaser => Model::MiningLaserTurret,
            WeaponKind::Cannon => Model::CannonTurret,
            WeaponKind::ChargeCannon => Model::ChargeCannonTurret,
            WeaponKind::GrenadeLauncher => Model::GrenadeLauncherTurret,
            WeaponKind::IonCannon => Model::IonCannonTurret,
        }
    }
}

impl Model {
    /// The model of a derelict; a derelict ship has none, it is built from its modules
    /// (`ship_model`).
    pub fn of_derelict(kind: &DerelictKind) -> Option<Model> {
        match kind {
            DerelictKind::Wreck => Some(Model::Wreck),
            DerelictKind::Satellite => Some(Model::Satellite),
            DerelictKind::Ship(_) | DerelictKind::GuardShip(_) => None,
        }
    }
}

/// What a glTF material stands for, recognised by its name (see `style.py`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Surface {
    /// Drawn in its own colour.
    Paint,
    /// Repainted by the caller, in the player's colour.
    Team,
    Lamp(Lamp),
    /// The fill strip in a cargo pod's window; pods fill in this order.
    CargoFill(usize),
    /// The torn-open roof of a transport's cargo container, numbered like the fills.
    Breach(usize),
}

impl Surface {
    /// The surface a glTF material name stands for: any name but team paint's and the
    /// lamps' is paint.
    fn of(material_name: Option<&str>) -> Surface {
        match material_name {
            Some("team") => Surface::Team,
            Some("lamp.glow") => Surface::Lamp(Lamp::Glow),
            Some("lamp.lens") => Surface::Lamp(Lamp::Lens),
            Some("lamp.window") => Surface::Lamp(Lamp::Window),
            Some("lamp.nav_red") => Surface::Lamp(Lamp::NavRed),
            Some("lamp.nav_green") => Surface::Lamp(Lamp::NavGreen),
            Some("lamp.signal") => Surface::Lamp(Lamp::Signal),
            Some("lamp.beacon") => Surface::Lamp(Lamp::Beacon),
            Some("lamp.hopper") => Surface::Lamp(Lamp::Hopper),
            Some("lamp.press") => Surface::Lamp(Lamp::Press),
            Some("lamp.core") => Surface::Lamp(Lamp::Core),
            Some(name) => {
                let numbered = |prefix: &str| {
                    name.strip_prefix(prefix)
                        .and_then(|index| index.parse().ok())
                };
                match (
                    numbered("cargo."),
                    numbered("breach."),
                    numbered("lamp.chase."),
                ) {
                    (Some(index), _, _) => Surface::CargoFill(index),
                    (None, Some(index), _) => Surface::Breach(index),
                    (None, None, Some(index)) => Surface::Lamp(Lamp::Chase(index)),
                    (None, None, None) => Surface::Paint,
                }
            }
            None => Surface::Paint,
        }
    }
}

/// A light on a model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lamp {
    /// Engine cores.
    Glow,
    /// Headlights, searchlights, guide and runway lights.
    Lens,
    /// A window of the base station with somebody in.
    Window,
    NavRed,
    NavGreen,
    /// A canister's lamps, which say what state it is in ([`CanisterSignal`]).
    Signal,
    /// A mining rig's turning beacon.
    Beacon,
    /// The rim of a mining rig's hopper, glowing in its substances' colour.
    Hopper,
    /// The bed of a compressing rig's press, in pressed Brack's colour.
    Press,
    /// The glass of a synthesizer's core, in fused substance's colour.
    Core,
    /// A rig's or canister depot's running lamps, the `n`th of each row; they light in turn.
    Chase(usize),
}

#[derive(Clone, Copy, Debug)]
enum Blink {
    Steady,
    /// Always on, at this many times the lamp colour: brighter than steady lamps, to be seen
    /// from afar.
    Bright(f32),
    /// On for `duration` every `period` seconds, starting `phase` seconds in, at
    /// `brightness` times the lamp colour; barely glowing in between.
    Flash {
        period: f32,
        duration: f32,
        phase: f32,
        brightness: f32,
    },
}

/// How bright a steady lamp glows, in multiples of its colour (bloom picks it up).
const STEADY_BRIGHTNESS: f32 = 2.5;
/// A blinking lamp between flashes: the lens still catches a little light.
const UNLIT_BRIGHTNESS: f32 = 0.08;

/// How a `lamp` of a sentry of this `stance` blinks: the beacon of one that is hostile to a
/// player hurries.
fn sentry_blink(lamp: Lamp, stance: SentryStance) -> Blink {
    match (lamp, stance) {
        (Lamp::NavRed | Lamp::NavGreen, SentryStance::Hostile) => Blink::Flash {
            period: 0.25,
            duration: 0.12,
            phase: 0.0,
            brightness: 8.0,
        },
        (_, SentryStance::Arena | SentryStance::Peaceful | SentryStance::Hostile) => {
            Model::SentryBase.blink(lamp)
        }
    }
}

impl Blink {
    fn brightness(self, seconds: f32) -> f32 {
        match self {
            Blink::Steady => STEADY_BRIGHTNESS,
            Blink::Bright(brightness) => brightness,
            Blink::Flash {
                period,
                duration,
                phase,
                brightness,
            } => {
                if (seconds - phase).rem_euclid(period) < duration {
                    brightness
                } else {
                    UNLIT_BRIGHTNESS
                }
            }
        }
    }
}

/// A lamp on a spawned model, so its owner can switch it off (a dead sentry's, a loose
/// rig's).
#[derive(Component)]
pub struct ModelLamp(Lamp);

impl ModelLamp {
    /// Whether this is a rig's hopper rim.
    pub fn is_hopper(&self) -> bool {
        self.0 == Lamp::Hopper
    }

    /// Whether this is the glass of a synthesizer's core.
    pub fn is_core(&self) -> bool {
        self.0 == Lamp::Core
    }

    /// Whether this is one of the running lamps that light in turn.
    pub fn is_running_lamp(&self) -> bool {
        matches!(self.0, Lamp::Chase(_))
    }

    /// Whether this is one of a transport's lamps that lead into its berth and mark its
    /// rear end.
    pub fn is_docking_light(&self) -> bool {
        matches!(self.0, Lamp::Chase(_) | Lamp::Beacon)
    }
}

/// How bright a full fill strip glows, in multiples of its colour.
const CARGO_FILL_BRIGHTNESS: f32 = 2.5;

/// A fill strip on a spawned model (a ship's cargo pod, a transport's container, a
/// canister's window): shown as long as the share of the whole that its pod holds (a
/// transport's: of its container), growing along the strip.
#[derive(Component)]
pub(crate) struct CargoFill {
    /// The pods fill in order: this one once the ones before it are full.
    index: usize,
    /// Out of this many pods.
    pods: usize,
    shape: FillShape,
}

impl CargoFill {
    /// The `index`th of `pods` strips, spanning `min` to `max` in its parent's frame.
    pub(crate) fn new(index: usize, pods: usize, min: Vec3, max: Vec3) -> Self {
        Self {
            index,
            pods,
            shape: FillShape::of(min, max),
        }
    }
}

/// Where a fill strip starts and which way it grows, in the model's frame.
#[derive(Clone, Copy, Debug, PartialEq)]
struct FillShape {
    /// Unit X or Y: along the strip's longer side.
    axis: Vec3,
    /// Where (m, along `axis`) it starts: the end nearer the model's centre (a pod's
    /// inboard end), or the negative one for a strip across the centre (from a
    /// canister's foot).
    start: f32,
}

impl FillShape {
    /// Of a strip that spans `min` to `max`.
    fn of(min: Vec3, max: Vec3) -> Self {
        let size = max - min;
        let (axis, min, max) = if size.x >= size.y {
            (Vec3::X, min.x, max.x)
        } else {
            (Vec3::Y, min.y, max.y)
        };
        const CENTRED: f32 = 1e-3;
        let start = if max.abs() < min.abs() - CENTRED {
            max
        } else {
            min
        };
        Self { axis, start }
    }

    /// The strip's transform when `share` of it is filled: scaled along its axis about
    /// its start.
    fn transform(self, share: f32) -> Transform {
        Transform::from_translation(self.axis * self.start * (1.0 - share))
            .with_scale(Vec3::ONE + self.axis * (share - 1.0))
    }
}

/// A transport container's torn-open roof on a spawned transport, shown once the container
/// is shot open.
#[derive(Component)]
struct ContainerBreach {
    index: usize,
}

/// A model as the GPU gets it.
struct ModelAssets {
    body: Handle<Mesh>,
    body_material: Handle<SceneMaterial>,
    team_paint: Option<Handle<Mesh>>,
    lamps: Vec<LampAssets>,
    /// In fill order.
    cargo_fills: Vec<CargoFillAssets>,
    /// In the containers' order.
    breaches: Vec<Handle<Mesh>>,
}

struct CargoFillAssets {
    mesh: Handle<Mesh>,
    material: Handle<SceneMaterial>,
    shape: FillShape,
}

struct LampAssets {
    lamp: Lamp,
    mesh: Handle<Mesh>,
    /// How it can look: one look for most lamps, a canister's signal lamps one per
    /// [`CanisterSignal`] in its order, a mining rig's hopper one per [`DepositKind`] by
    /// worth.
    /// Instances start with the first.
    looks: Vec<LampLook>,
}

struct LampLook {
    /// Shared by every instance of the model, so they blink together.
    material: Handle<SceneMaterial>,
    color: LinearRgba,
    blink: Blink,
}

impl ModelAssets {
    /// The body goes on `entity`, team paint and lamps on children, so they hide and move
    /// with it. Team paint shows in `team_paint`, if the model has any.
    fn insert_visuals(
        &self,
        entity: &mut EntityCommands,
        team_paint: Option<&Handle<SceneMaterial>>,
    ) {
        entity.insert((
            Mesh3d(self.body.clone()),
            MeshMaterial3d(self.body_material.clone()),
        ));
        if let (Some(mesh), Some(material)) = (&self.team_paint, team_paint) {
            entity.with_child((Mesh3d(mesh.clone()), MeshMaterial3d(material.clone())));
        }
        for lamp in &self.lamps {
            entity.with_child((
                ModelLamp(lamp.lamp),
                Mesh3d(lamp.mesh.clone()),
                MeshMaterial3d(lamp.looks[0].material.clone()),
            ));
        }
        let pods = self.cargo_fills.len();
        for (index, fill) in self.cargo_fills.iter().enumerate() {
            entity.with_child((
                CargoFill {
                    index,
                    pods,
                    shape: fill.shape,
                },
                Mesh3d(fill.mesh.clone()),
                MeshMaterial3d(fill.material.clone()),
                Visibility::Hidden,
            ));
        }
        for (index, mesh) in self.breaches.iter().enumerate() {
            entity.with_child((
                ContainerBreach { index },
                Mesh3d(mesh.clone()),
                MeshMaterial3d(self.body_material.clone()),
                Visibility::Hidden,
            ));
        }
    }
}

/// The meshes of a ship's module (`ship_model.rs`), or of a GuardShip's whole hull
/// (`guards.rs`), whose owners bring the materials.
pub(crate) struct ModuleModelMeshes {
    /// Coloured per vertex, with a finish per vertex (`SceneSurface::Model`).
    pub body: Mesh,
    pub team_paint: Option<Mesh>,
    /// What glows steadily: an engine's throat, a reactor, running lights.
    pub glow: Option<Mesh>,
    pub cargo_fill: Option<Mesh>,
}

/// Loads the module model `file_name` from `assets/models`; `None` (logged) if it fails.
pub(crate) fn load_module_model(
    asset_files: &AssetFiles,
    file_name: &str,
) -> Option<ModuleModelMeshes> {
    match ModelMeshes::load(asset_files, file_name, Vec3::ONE) {
        Ok(meshes) => Some(ModuleModelMeshes {
            body: meshes.body,
            team_paint: meshes.team_paint,
            glow: meshes
                .lamps
                .into_iter()
                .find(|lamp| matches!(lamp.lamp, Lamp::Glow | Lamp::Lens))
                .map(|lamp| lamp.mesh),
            cargo_fill: meshes.cargo_fills.into_iter().next().map(|fill| fill.mesh),
        }),
        Err(error) => {
            error!("loading {file_name}, drawing a placeholder: {error}");
            None
        }
    }
}

/// Every model, `None` where it failed to load.
#[derive(Resource)]
pub struct Models([Option<ModelAssets>; Model::ALL.len()]);

impl Models {
    /// Puts `model`'s visuals on `entity` (see [`ModelAssets::insert_visuals`]). If it
    /// failed to load, only `Visibility`, which the mesh would have brought, so the
    /// entity's other children (a ship's turret and flames) still show.
    pub fn insert_visuals(
        &self,
        model: Model,
        entity: &mut EntityCommands,
        team_paint: Option<&Handle<SceneMaterial>>,
    ) {
        let index = Model::ALL
            .iter()
            .position(|&candidate| candidate == model)
            .expect("every model is in ALL");
        match &self.0[index] {
            Some(assets) => assets.insert_visuals(entity, team_paint),
            None => {
                entity.insert_if_new(Visibility::default());
            }
        }
    }

    /// The material of a canister's signal lamps with `signal`, if the canister loaded.
    pub fn canister_signal(&self, signal: CanisterSignal) -> Option<&Handle<SceneMaterial>> {
        let look = CanisterSignal::ALL
            .iter()
            .position(|&candidate| candidate == signal)
            .expect("every signal is in ALL");
        self.lamp_look(Model::Canister, Lamp::Signal, look)
    }

    /// The material of a `lamp` on a sentry's `model` that takes this `stance`, if it loaded.
    pub fn sentry_lamp(
        &self,
        model: Model,
        lamp: &ModelLamp,
        stance: SentryStance,
    ) -> Option<&Handle<SceneMaterial>> {
        let look = SentryStance::ALL
            .iter()
            .position(|&candidate| candidate == stance)
            .expect("every stance is in ALL");
        self.lamp_look(model, lamp.0, look)
    }

    /// The material of a mining rig's hopper rim on substances of `kind`, if the rig loaded.
    pub fn rig_hopper(&self, kind: DepositKind) -> Option<&Handle<SceneMaterial>> {
        let look = DepositKind::BY_WORTH
            .iter()
            .position(|&candidate| candidate == kind)
            .expect("every kind is in BY_WORTH");
        self.lamp_look(Model::RigBase, Lamp::Hopper, look)
    }

    fn lamp_look(&self, model: Model, lamp: Lamp, look: usize) -> Option<&Handle<SceneMaterial>> {
        let index = Model::ALL
            .iter()
            .position(|&candidate| candidate == model)
            .expect("every model is in ALL");
        let lamp = self.0[index]
            .as_ref()?
            .lamps
            .iter()
            .find(|candidate| candidate.lamp == lamp)?;
        Some(&lamp.looks.get(look)?.material)
    }
}

impl FromWorld for Models {
    fn from_world(world: &mut World) -> Self {
        let scene_buffers = world.resource::<SceneBuffers>().clone();
        let model_texture = world.resource::<ModelTexture>().clone();
        let asset_files = world.resource::<AssetFiles>().clone();
        Self(Model::ALL.map(|model| {
            let file_name = model.file_name();
            let meshes = match ModelMeshes::load(&asset_files, file_name, Vec3::ONE) {
                Ok(meshes) => meshes,
                Err(error) => {
                    error!("loading {file_name}, leaving {model:?} undrawn: {error}");
                    return None;
                }
            };
            let sight_fog = model.sight_fog();
            let mut mesh_assets = world.resource_mut::<Assets<Mesh>>();
            let body = mesh_assets.add(meshes.body);
            let team_paint = meshes.team_paint.map(|mesh| mesh_assets.add(mesh));
            let lamp_meshes: Vec<_> = meshes
                .lamps
                .into_iter()
                .map(|lamp| (lamp.lamp, lamp.color, mesh_assets.add(lamp.mesh)))
                .collect();
            let breaches = meshes
                .breaches
                .into_iter()
                .map(|mesh| mesh_assets.add(mesh))
                .collect();
            let fill_meshes: Vec<_> = meshes
                .cargo_fills
                .into_iter()
                .map(|fill| (fill.color, fill.shape, mesh_assets.add(fill.mesh)))
                .collect();
            let mut materials = world.resource_mut::<Assets<SceneMaterial>>();
            // White: the models bring their colours and finishes per vertex.
            let body_material = materials.add(model_scene_material(
                &scene_buffers,
                StandardMaterial::from_color(Color::WHITE),
                &model_texture,
                sight_fog,
            ));
            let mut glowing = |emissive: LinearRgba| {
                let base = StandardMaterial {
                    base_color: Color::BLACK,
                    emissive,
                    ..default()
                };
                materials.add(scene_material(&scene_buffers, base, sight_fog))
            };
            let lamps = lamp_meshes
                .into_iter()
                .map(|(lamp, color, mesh)| {
                    let looks: Vec<(LinearRgba, Blink)> = match (model, lamp) {
                        (Model::Canister, Lamp::Signal) => CanisterSignal::ALL
                            .iter()
                            .map(|signal| (signal.color(color), signal.blink()))
                            .collect(),
                        (Model::RigBase, Lamp::Hopper) => DepositKind::BY_WORTH
                            .iter()
                            .map(|&kind| {
                                let color = substance_light(kind.substance());
                                (color, model.blink(lamp))
                            })
                            .collect(),
                        (Model::CompressingRigBase, Lamp::Hopper | Lamp::Press) => {
                            let color = substance_light(SubstanceKind::Pressed);
                            vec![(color, model.blink(lamp))]
                        }
                        (Model::Synthesizer, Lamp::Core) => {
                            let color = substance_light(SubstanceKind::Fused);
                            vec![(color, model.blink(lamp))]
                        }
                        // The searchlight's lens and the beacon glow in its light's colour,
                        // as bright as the glTF's lenses.
                        (Model::SentryBase | Model::SentryHead, _) => SentryStance::ALL
                            .iter()
                            .map(|&stance| {
                                let light = stance.light_color();
                                let brightest = light.red.max(light.green).max(light.blue);
                                (light * (1.0 / brightest), sentry_blink(lamp, stance))
                            })
                            .collect(),
                        _ => vec![(color, model.blink(lamp))],
                    };
                    let looks = looks
                        .into_iter()
                        .map(|(color, blink)| LampLook {
                            material: glowing(color * blink.brightness(0.0)),
                            color,
                            blink,
                        })
                        .collect();
                    LampAssets { lamp, mesh, looks }
                })
                .collect();
            let cargo_fills = fill_meshes
                .into_iter()
                .map(|(color, shape, mesh)| CargoFillAssets {
                    mesh,
                    material: glowing(color * CARGO_FILL_BRIGHTNESS),
                    shape,
                })
                .collect();
            Some(ModelAssets {
                body,
                body_material,
                team_paint,
                lamps,
                cargo_fills,
                breaches,
            })
        }))
    }
}

/// What the windows of a synthesizer's tanks show, in the order of their strips.
const TANKS: [SubstanceKind; 2] = [SubstanceKind::Brack, SubstanceKind::Halcene];

/// What a fill strip that shows what it holds glows in, in the order of
/// [`SubstanceKind::BY_WORTH`].
#[derive(Resource)]
struct FillMaterials([Handle<SceneMaterial>; SubstanceKind::BY_WORTH.len()]);

impl FromWorld for FillMaterials {
    fn from_world(world: &mut World) -> Self {
        let scene_buffers = world.resource::<SceneBuffers>().clone();
        let mut materials = world.resource_mut::<Assets<SceneMaterial>>();
        Self(SubstanceKind::BY_WORTH.map(|kind| {
            let base = StandardMaterial {
                base_color: Color::BLACK,
                emissive: substance_light(kind) * CARGO_FILL_BRIGHTNESS,
                ..default()
            };
            materials.add(scene_material(&scene_buffers, base, SightFog::Fogged))
        }))
    }
}

impl FillMaterials {
    fn of(&self, kind: SubstanceKind) -> &Handle<SceneMaterial> {
        let index = SubstanceKind::BY_WORTH
            .iter()
            .position(|&candidate| candidate == kind)
            .expect("every kind is in BY_WORTH");
        &self.0[index]
    }
}

/// Switches blinking lamps on and off. Their materials only change on a switch, which
/// keeps their bind groups from re-uploading every frame.
fn blink_lamps(time: Res<Time>, models: Res<Models>, mut materials: ResMut<Assets<SceneMaterial>>) {
    let seconds = time.elapsed_secs();
    for lamp in models
        .0
        .iter()
        .flatten()
        .flat_map(|model| &model.lamps)
        .flat_map(|lamp| &lamp.looks)
    {
        let emissive = lamp.color * lamp.blink.brightness(seconds);
        // `AssetMut` only marks the material modified when written to, so reading it costs nothing.
        if let Some(mut material) = materials.get_mut(&lamp.material)
            && material.base.emissive != emissive
        {
            material.base.emissive = emissive;
        }
    }
}

/// Grows each fill strip with the share of the whole that its pod holds: of a ship's
/// hold or a canister (loose or on a mount), or how full its transport's container is. All but a
/// ship's pods are in the colour of the most valuable substance they hold: what a ship carries is
/// for a scanner to find out.
#[allow(clippy::too_many_arguments)]
fn fill_strips(
    mut fills: Query<(
        &CargoFill,
        &ChildOf,
        &mut Transform,
        &mut Visibility,
        &mut MeshMaterial3d<SceneMaterial>,
    )>,
    materials: Res<FillMaterials>,
    ships: Query<&HoldFill>,
    transports: Query<&Transport>,
    canisters: Query<&Canister>,
    mounted_canisters: Query<&MountedCanisterModel>,
    rigs: Query<(&Rig, &Machine)>,
    synthesizers: Query<&Synthesizer>,
    transport_config: Res<TransportConfig>,
    canister_config: Res<CanisterConfig>,
    rig_config: Res<RigConfig>,
    synthesizer_config: Res<SynthesizerConfig>,
) {
    for (fill, parent, mut transform, mut visibility, mut material) in &mut fills {
        // Of the whole the pods share, in order.
        let pod_share = |filled: f32| filled * fill.pods as f32 - fill.index as f32;
        let (share, shown) = if let Ok(hold_fill) = ships.get(parent.parent()) {
            (pod_share(hold_fill.share()), None)
        } else if let Ok(transport) = transports.get(parent.parent()) {
            let container = transport.containers.get(fill.index);
            let substances = container.map_or(Substances::NONE, |container| container.substances());
            let capacity = transport_config.container_capacity.max(1);
            (
                substances.units() as f32 / capacity as f32,
                substances.best_kind(),
            )
        } else if let Ok(substances) = canisters
            .get(parent.parent())
            .map(|canister| canister.substances)
            .or_else(|_| {
                mounted_canisters
                    .get(parent.parent())
                    .map(|model| model.substances)
            })
        {
            let filled = substances.units() as f32 / canister_config.capacity.max(1) as f32;
            (pod_share(filled), substances.best_kind())
        } else if let Ok((rig, machine)) = rigs.get(parent.parent()) {
            let MachineKind::Rig(kind) = machine.kind else {
                continue;
            };
            (
                pod_share(rig_config.store_fill(kind, &rig.store)),
                rig.store.best_kind(),
            )
        } else if let Ok(synthesizer) = synthesizers.get(parent.parent())
            && let Some(&kind) = TANKS.get(fill.index)
        {
            let capacity = synthesizer_config.capacity(kind).max(1);
            let units = synthesizer.store.units_of(kind);
            (units as f32 / capacity as f32, Some(kind))
        } else {
            continue;
        };
        if let Some(kind) = shown
            && material.0 != *materials.of(kind)
        {
            material.0 = materials.of(kind).clone();
        }
        let share = share.clamp(0.0, 1.0);
        transform.set_if_neq(fill.shape.transform(share));
        visibility.set_if_neq(if share > 0.0 {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
    }
}

/// Shows the torn-open roof of each transport container that has been shot open.
fn show_container_breaches(
    mut breaches: Query<(&ContainerBreach, &ChildOf, &mut Visibility)>,
    transports: Query<&Transport, Changed<Transport>>,
) {
    for (breach, parent, mut visibility) in &mut breaches {
        let Ok(transport) = transports.get(parent.parent()) else {
            continue;
        };
        let breached = matches!(
            transport.containers.get(breach.index),
            Some(Container::Breached)
        );
        visibility.set_if_neq(if breached {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
    }
}

/// A model's meshes before upload, in the game's frame: Z up, metres.
struct ModelMeshes {
    /// Everything painted in its own colour, with a colour and a finish per vertex.
    body: Mesh,
    /// With a finish per vertex; the caller colours it.
    team_paint: Option<Mesh>,
    lamps: Vec<LampMesh>,
    /// In fill order.
    cargo_fills: Vec<CargoFillMesh>,
    /// In the containers' order; coloured and finished per vertex, like the body.
    breaches: Vec<Mesh>,
}

struct CargoFillMesh {
    /// The material colour (linear), which the fill glows in.
    color: LinearRgba,
    shape: FillShape,
    mesh: Mesh,
}

struct LampMesh {
    lamp: Lamp,
    /// The material colour (linear), which the lamp glows in.
    color: LinearRgba,
    mesh: Mesh,
}

/// Vertices and triangles collected for one mesh.
#[derive(Default)]
struct MeshBuilder {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    colors: Vec<[f32; 4]>,
    /// The metallic and the perceptual roughness of each vertex's material.
    finishes: Vec<[f32; 2]>,
    indices: Vec<u32>,
}

/// What a built mesh's vertices carry of their materials' looks.
#[derive(Clone, Copy)]
enum VertexLook {
    /// Nothing: it glows in one colour.
    Glow,
    /// Their finish: the caller picks the colour.
    Finish,
    ColorAndFinish,
}

impl MeshBuilder {
    fn build(self, look: VertexLook) -> Mesh {
        let mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, self.positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, self.normals)
        .with_inserted_indices(Indices::U32(self.indices));
        match look {
            VertexLook::Glow => mesh,
            VertexLook::Finish => mesh.with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, self.finishes),
            VertexLook::ColorAndFinish => mesh
                .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, self.colors)
                .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, self.finishes),
        }
    }
}

impl ModelMeshes {
    /// Loads every triangle primitive of the default scene of `file_name` (in
    /// `assets/models`), with node transforms applied, rotated from glTF's Y up to our Z up
    /// (like asteroid models), then scaled by `scale`.
    fn load(asset_files: &AssetFiles, file_name: &str, scale: Vec3) -> Result<Self, gltf::Error> {
        let file = asset_files.read(&format!("models/{file_name}"))?;
        let (document, buffers, _images) = gltf::import_slice(file)?;
        let mut body = MeshBuilder::default();
        let mut team_paint: Option<MeshBuilder> = None;
        let mut lamps: Vec<(Lamp, LinearRgba, MeshBuilder)> = Vec::new();
        let mut cargo_fills: Vec<(usize, LinearRgba, MeshBuilder)> = Vec::new();
        let mut breaches: Vec<(usize, MeshBuilder)> = Vec::new();

        let y_up_to_z_up =
            Mat4::from_scale(scale) * Mat4::from_rotation_x(std::f32::consts::FRAC_PI_2);
        let roots = document
            .default_scene()
            .or_else(|| document.scenes().next())
            .into_iter()
            .flat_map(|scene| scene.nodes());
        let mut stack: Vec<(gltf::Node, Mat4)> = roots.map(|node| (node, y_up_to_z_up)).collect();
        while let Some((node, parent)) = stack.pop() {
            let transform = parent * Mat4::from_cols_array_2d(&node.transform().matrix());
            stack.extend(node.children().map(|child| (child, transform)));
            let Some(mesh) = node.mesh() else { continue };
            let normal_matrix = Mat3::from_mat4(transform).inverse().transpose();
            // A mirroring node transform flips the winding.
            let flip = transform.determinant() < 0.0;

            for primitive in mesh.primitives() {
                if primitive.mode() != gltf::mesh::Mode::Triangles {
                    continue;
                }
                let reader = primitive.reader(|buffer| Some(&buffers[buffer.index()]));
                let (Some(positions), Some(normals)) =
                    (reader.read_positions(), reader.read_normals())
                else {
                    continue;
                };
                let material = primitive.material();
                let pbr = material.pbr_metallic_roughness();
                let [red, green, blue, alpha] = pbr.base_color_factor();
                let finish = [pbr.metallic_factor(), pbr.roughness_factor()];
                let color = LinearRgba::new(red, green, blue, alpha);
                let builder = match Surface::of(material.name()) {
                    Surface::Paint => &mut body,
                    Surface::Team => team_paint.get_or_insert_default(),
                    Surface::Lamp(lamp) => {
                        match lamps.iter().position(|(existing, _, _)| *existing == lamp) {
                            Some(index) => &mut lamps[index].2,
                            None => {
                                lamps.push((lamp, color, MeshBuilder::default()));
                                &mut lamps.last_mut().unwrap().2
                            }
                        }
                    }
                    Surface::CargoFill(index) => match cargo_fills
                        .iter()
                        .position(|(existing, _, _)| *existing == index)
                    {
                        Some(position) => &mut cargo_fills[position].2,
                        None => {
                            cargo_fills.push((index, color, MeshBuilder::default()));
                            &mut cargo_fills.last_mut().unwrap().2
                        }
                    },
                    Surface::Breach(index) => {
                        match breaches.iter().position(|(existing, _)| *existing == index) {
                            Some(position) => &mut breaches[position].1,
                            None => {
                                breaches.push((index, MeshBuilder::default()));
                                &mut breaches.last_mut().unwrap().1
                            }
                        }
                    }
                };
                let base = builder.positions.len() as u32;
                builder.positions.extend(
                    positions.map(|p| transform.transform_point3(Vec3::from_array(p)).to_array()),
                );
                builder.normals.extend(normals.map(|n| {
                    (normal_matrix * Vec3::from_array(n))
                        .normalize_or_zero()
                        .to_array()
                }));
                let vertex_count = builder.positions.len() as u32 - base;
                builder.colors.extend(std::iter::repeat_n(
                    color.to_f32_array(),
                    vertex_count as usize,
                ));
                builder
                    .finishes
                    .extend(std::iter::repeat_n(finish, vertex_count as usize));
                let indices: Vec<u32> = match reader.read_indices() {
                    Some(indices) => indices.into_u32().collect(),
                    None => (0..vertex_count).collect(),
                };
                builder
                    .indices
                    .extend(indices.as_chunks::<3>().0.iter().flat_map(|&[a, b, c]| {
                        if flip {
                            [base + a, base + c, base + b]
                        } else {
                            [base + a, base + b, base + c]
                        }
                    }));
            }
        }

        cargo_fills.sort_by_key(|(index, ..)| *index);
        let cargo_fills = cargo_fills
            .into_iter()
            .map(|(_, color, builder)| {
                let positions = builder
                    .positions
                    .iter()
                    .map(|&position| Vec3::from(position));
                let (min, max) = positions.fold((Vec3::MAX, Vec3::MIN), |(min, max), p| {
                    (min.min(p), max.max(p))
                });
                CargoFillMesh {
                    color,
                    shape: FillShape::of(min, max),
                    mesh: builder.build(VertexLook::Glow),
                }
            })
            .collect();
        breaches.sort_by_key(|(index, _)| *index);
        Ok(Self {
            breaches: breaches
                .into_iter()
                .map(|(_, builder)| builder.build(VertexLook::ColorAndFinish))
                .collect(),
            body: body.build(VertexLook::ColorAndFinish),
            team_paint: team_paint.map(|builder| builder.build(VertexLook::Finish)),
            lamps: lamps
                .into_iter()
                .map(|(lamp, color, builder)| LampMesh {
                    lamp,
                    color,
                    mesh: builder.build(VertexLook::Glow),
                })
                .collect(),
            cargo_fills,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(model: Model) -> ModelMeshes {
        ModelMeshes::load(&AssetFiles::Embedded, model.file_name(), Vec3::ONE).unwrap()
    }

    fn mesh_bounds(mesh: &Mesh) -> (Vec3, Vec3) {
        let positions = mesh
            .attribute(Mesh::ATTRIBUTE_POSITION)
            .unwrap()
            .as_float3()
            .unwrap();
        positions
            .iter()
            .fold((Vec3::MAX, Vec3::MIN), |(min, max), &p| {
                (min.min(Vec3::from(p)), max.max(Vec3::from(p)))
            })
    }

    /// The bounds of everything in the model.
    fn bounds(meshes: &ModelMeshes) -> (Vec3, Vec3) {
        let all = std::iter::once(&meshes.body)
            .chain(&meshes.team_paint)
            .chain(meshes.lamps.iter().map(|lamp| &lamp.mesh));
        let positions = all.flat_map(|mesh| {
            mesh.attribute(Mesh::ATTRIBUTE_POSITION)
                .unwrap()
                .as_float3()
                .unwrap()
                .iter()
        });
        positions.fold((Vec3::MAX, Vec3::MIN), |(min, max), &p| {
            (min.min(Vec3::from(p)), max.max(Vec3::from(p)))
        })
    }

    fn assert_inside(model: Model, min: Vec2, max: Vec2) {
        let tolerance = 0.1;
        let (model_min, model_max) = bounds(&load(model));
        assert!(
            model_min.xy().cmpge(min - tolerance).all()
                && model_max.xy().cmple(max + tolerance).all(),
            "{model:?}: {model_min} {model_max}"
        );
    }

    /// How far (m) `point` lies outside a convex, counter-clockwise `outline`, at least:
    /// past its corners it is farther than that.
    fn distance_outside(point: Vec2, outline: &[Vec2]) -> f32 {
        (0..outline.len())
            .map(|i| {
                let (from, to) = (outline[i], outline[(i + 1) % outline.len()]);
                (point - from).perp_dot((to - from).normalize())
            })
            .fold(f32::MIN, f32::max)
    }

    /// The models sit on the sim's shapes: what you see is what you hit. (The turning
    /// parts, turret and sentry head, reach past them with their barrels.)
    #[test]
    fn models_match_their_sim_shapes() {
        let modules = ModuleConfig::default();
        for kind in [DerelictKind::Wreck, DerelictKind::Satellite] {
            let parts = kind.parts(&modules);
            let model = Model::of_derelict(&kind).unwrap();
            let mesh = load(model).body;
            let vertices: Vec<Vec2> = mesh
                .attribute(Mesh::ATTRIBUTE_POSITION)
                .unwrap()
                .as_float3()
                .unwrap()
                .iter()
                .map(|&vertex| Vec3::from(vertex).xy())
                .collect();
            // Nothing sticks out of the parts, or fills the gaps between them ...
            let tolerance = 0.15;
            for &vertex in &vertices {
                assert!(
                    parts
                        .iter()
                        .any(|part| distance_outside(vertex, &part.outline) < tolerance),
                    "{model:?} has {vertex} outside its parts"
                );
            }
            // ... and each part has something to see at its every corner.
            for corner in parts.iter().flat_map(|part| &part.outline) {
                let nearest = vertices
                    .iter()
                    .map(|vertex| vertex.distance(*corner))
                    .fold(f32::MAX, f32::min);
                assert!(
                    nearest < 0.15,
                    "{model:?} has nothing at {corner}: {nearest}"
                );
            }
            let (min, _) = bounds(&load(model));
            assert!(
                min.z > -kind.height() * 0.5 - 0.1,
                "{kind:?} sits on the plane like its occluder: {min}"
            );
        }
        let half_size = TransportConfig::default().half_size;
        assert_inside(Model::Transport, -half_size, half_size);
        // Each container's window and torn-open roof lie on its hit zone, which reaches out
        // to the hull's flank, where the shots land.
        let transport = load(Model::Transport);
        let zones = TransportConfig::default().containers;
        assert_eq!(
            (transport.cargo_fills.len(), transport.breaches.len()),
            (zones.len(), zones.len())
        );
        for (index, zone) in zones.iter().enumerate() {
            assert!(
                zone.min.cmpge(-half_size).all() && zone.max.cmple(half_size).all(),
                "zone {index} is on the hull: {zone:?}"
            );
            assert!(
                zone.min.x.abs() == half_size.x || zone.max.x.abs() == half_size.x,
                "zone {index} reaches the flank: {zone:?}"
            );
            for (part, mesh) in [
                ("window", &transport.cargo_fills[index].mesh),
                ("breach", &transport.breaches[index]),
            ] {
                let (min, max) = mesh_bounds(mesh);
                let inside =
                    zone.inflate(0.01).contains(min.xy()) && zone.inflate(0.01).contains(max.xy());
                // Most of the zone's width, not a corner of it.
                let covers = max.x - min.x > zone.width() * 0.6;
                assert!(
                    inside && covers,
                    "container {index}'s {part} {min} {max} lies on its zone {zone:?}"
                );
            }
        }
        let half_size = SentryConfig::default().body.half_size;
        assert_inside(Model::SentryBase, -half_size, half_size);
        let half_size = CanisterConfig::default().half_size;
        assert_inside(Model::Canister, -half_size, half_size);
        for (model, kind) in [
            (Model::RigBase, RigKind::Mining),
            (Model::CompressingRigBase, RigKind::Compressing),
        ] {
            let half_size = RigConfig::default().of(kind).body.half_size;
            assert_inside(model, -half_size, half_size);
        }
        let half_size = DepotConfig::default().body.half_size;
        assert_inside(Model::Depot, -half_size, half_size);
        let half_size = SynthesizerConfig::default().body.half_size;
        assert_inside(Model::Synthesizer, -half_size, half_size);
        // The hazards fill their bodies; what sticks out (aerials, claws, prongs) is small.
        for (model, radius) in [
            (Model::Mine, MineConfig::default().radius),
            (Model::Seeker, SeekerConfig::default().radius),
            (Model::Grappler, GrapplerConfig::default().radius),
            (Model::Scavenger, TugConfig::default().radius),
            (Model::Collector, TugConfig::default().radius),
            (Model::Nest, ScavengerConfig::default().nest_radius),
            (Model::BasicProbe, ProbeConfig::default().radius),
            (Model::DroneProbe, ProbeConfig::default().radius),
            (Model::Decoy, DecoyConfig::default().radius),
        ] {
            let (min, max) = bounds(&load(model));
            let reach = max.xy().max(-min.xy());
            assert!(
                reach.cmpgt(Vec2::splat(radius * 0.8)).all()
                    && reach.cmplt(Vec2::splat(radius * 1.7)).all(),
                "{model:?} of radius {radius}: {min} {max}"
            );
        }
        // Every turret turns on the same mount, and its barrel ends just short of where its
        // shots spawn.
        for (kind, muzzle_offset) in [
            (
                WeaponKind::MiningLaser,
                MiningLaserConfig::default().muzzle_offset,
            ),
            (WeaponKind::Cannon, CannonConfig::default().muzzle_offset),
            (
                WeaponKind::ChargeCannon,
                ChargeCannonConfig::default().muzzle_offset,
            ),
            (
                WeaponKind::GrenadeLauncher,
                GrenadeLauncherConfig::default().muzzle_offset,
            ),
            (
                WeaponKind::IonCannon,
                IonCannonConfig::default().muzzle_offset,
            ),
        ] {
            let (min, max) = bounds(&load(kind.into()));
            assert!(
                min.z.abs() < 0.01 && (min.x + max.x).abs() < 0.05,
                "{kind:?} sits on the mount: {min} {max}"
            );
            assert!(
                max.y < muzzle_offset && max.y > muzzle_offset - 0.4,
                "{kind:?}'s barrel ends just short of {muzzle_offset}: {max}"
            );
        }
    }

    #[test]
    fn models_have_their_lamps_and_paint() {
        let lamps = |model| {
            load(model)
                .lamps
                .into_iter()
                .map(|lamp| lamp.lamp)
                .collect::<Vec<_>>()
        };
        let found = lamps(Model::Transport);
        assert!(
            found.contains(&Lamp::NavRed) && found.contains(&Lamp::NavGreen),
            "Transport: {found:?}"
        );
        // Green blinking on a derelict reads as a salvage marker.
        for model in [Model::Wreck, Model::Satellite] {
            let found = lamps(model);
            assert!(
                found.contains(&Lamp::NavRed) && !found.contains(&Lamp::NavGreen),
                "{model:?}: {found:?}"
            );
        }
        assert!(
            lamps(Model::SentryHead).contains(&Lamp::Lens),
            "the searchlight"
        );
        for model in [
            Model::MiningLaserTurret,
            Model::CannonTurret,
            Model::ChargeCannonTurret,
            Model::GrenadeLauncherTurret,
            Model::IonCannonTurret,
        ] {
            assert!(lamps(model).contains(&Lamp::Lens), "{model:?}'s sight");
        }
        for model in Model::ALL {
            let painted = matches!(
                model,
                Model::MiningLaserTurret
                    | Model::CannonTurret
                    | Model::ChargeCannonTurret
                    | Model::GrenadeLauncherTurret
                    | Model::IonCannonTurret
                    | Model::BasicProbe
                    | Model::DroneProbe
                    | Model::Prospector
                    | Model::Decoy
                    | Model::GuardProbe
                    | Model::PickupBracket
                    | Model::ShieldCharge
                    | Model::RepairKit
                    | Model::Flare
                    | Model::Smoke
                    | Model::Relic
                    | Model::DataCore
                    | Model::WarpBeacon
                    | Model::Scrap
                    | Model::Electronics
                    | Model::DroneCore
                    | Model::Rocket
            );
            assert_eq!(load(model).team_paint.is_some(), painted, "{model:?}");
        }
        let found = lamps(Model::StationOutpost);
        assert!(found.contains(&Lamp::Window), "StationOutpost: {found:?}");
        // Six containers, filling front to back a pair at a time, each strip across the
        // hull, starting inboard.
        for model in [Model::Transport] {
            let fills = load(model).cargo_fills;
            assert_eq!(fills.len(), 6, "{model:?}");
            for pair in fills.chunks(2) {
                assert!(
                    pair.iter().all(|fill| fill.shape.axis == Vec3::X),
                    "{model:?}: across the hull"
                );
                assert!(
                    pair[0].shape.start < 0.0 && pair[1].shape.start > 0.0,
                    "{model:?}: left then right"
                );
                assert!(
                    (pair[0].shape.start + pair[1].shape.start).abs() < 1e-3,
                    "{model:?}: mirrored"
                );
            }
        }
        // The rigs: floodlights, their hopper's rim, a full row of running lamps, a window;
        // the beacon on its own model.
        for model in [Model::RigBase, Model::CompressingRigBase] {
            let found = lamps(model);
            assert!(
                found.contains(&Lamp::Lens) && found.contains(&Lamp::Hopper),
                "{model:?}: {found:?}"
            );
            for index in 0..RIG_CHASE_LAMPS {
                assert!(found.contains(&Lamp::Chase(index)), "{model:?}: {found:?}");
            }
            assert_eq!(load(model).cargo_fills.len(), 1, "{model:?}");
        }
        assert!(lamps(Model::CompressingRigBase).contains(&Lamp::Press));
        assert_eq!(lamps(Model::RigBeacon), vec![Lamp::Beacon]);
        // The synthesizer: its core, and a window along each tank.
        assert!(lamps(Model::Synthesizer).contains(&Lamp::Core));
        let fills = load(Model::Synthesizer).cargo_fills;
        assert_eq!(fills.len(), TANKS.len());
        assert!(fills.iter().all(|fill| fill.shape.axis == Vec3::Y));
        // The canister: signal lamps and one window, filling from its foot.
        assert_eq!(lamps(Model::Canister), vec![Lamp::Signal]);
        let fills = load(Model::Canister).cargo_fills;
        assert_eq!(fills.len(), 1);
        assert!(
            fills[0].shape.axis == Vec3::Y && fills[0].shape.start < 0.0,
            "{:?}",
            fills[0].shape
        );
    }

    /// Where the base station's modules will go (`mounts` in `tools/cad/kyper_cad/station.py`): each
    /// a node of its name, on the outside, facing away from the axis.
    #[test]
    fn the_station_has_its_mounts() {
        let path = format!("models/{}", Model::StationOutpost.file_name());
        let file = AssetFiles::Embedded.read(&path).unwrap();
        let (document, _, _) = gltf::import_slice(file).unwrap();
        let station = document.nodes().find(|node| {
            let name = node.name().unwrap_or_default();
            name == "station_outpost"
        });
        let station = station.expect("the root is the station");
        let to_z_up = Mat4::from_rotation_x(std::f32::consts::FRAC_PI_2)
            * Mat4::from_cols_array_2d(&station.transform().matrix());
        for name in [
            "mount.fabricator.ship_parts",
            "mount.fabricator.weapons",
            "mount.fabricator.equipment",
            "mount.arm.1",
            "mount.arm.2",
            "mount.berth",
        ] {
            let mount = station.children().find(|node| node.name() == Some(name));
            let mount = mount.unwrap_or_else(|| panic!("no {name}"));
            let transform = to_z_up * Mat4::from_cols_array_2d(&mount.transform().matrix());
            let place = transform.transform_point3(Vec3::ZERO).xy();
            let outwards = transform.transform_vector3(Vec3::Z).xy();
            assert!(place.length() > 4.0, "{name} at {place}");
            assert!(outwards.dot(place.normalize()) > 0.99, "{name}: {outwards}");
        }
    }

    #[test]
    fn missing_and_broken_models_are_errors() {
        let root = std::env::temp_dir().join(format!("kyper-models-{}", std::process::id()));
        std::fs::create_dir_all(root.join("models")).unwrap();
        std::fs::write(root.join("models/broken.glb"), b"not a model").unwrap();
        let asset_files = AssetFiles::Folder(root.clone());
        for file_name in ["broken.glb", "missing.glb"] {
            assert!(ModelMeshes::load(&asset_files, file_name, Vec3::ONE).is_err());
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_fill_strip_grows_from_its_start() {
        let shape = FillShape {
            axis: Vec3::Y,
            start: -0.3,
        };
        let half = shape.transform(0.5);
        // A strip from -0.3 to 0.3, half full, reaches from -0.3 to 0.
        assert!((half.transform_point(Vec3::new(0.0, -0.3, 0.0)).y + 0.3).abs() < 1e-6);
        assert!(half.transform_point(Vec3::new(0.0, 0.3, 0.0)).y.abs() < 1e-6);
        assert_eq!(shape.transform(1.0), Transform::IDENTITY);
    }

    #[test]
    fn flashes_are_short_and_bright() {
        let flash = Blink::Flash {
            period: 1.0,
            duration: 0.2,
            phase: 0.5,
            brightness: 4.0,
        };
        assert_eq!(flash.brightness(0.55), 4.0);
        assert_eq!(flash.brightness(0.8), UNLIT_BRIGHTNESS);
        assert_eq!(flash.brightness(0.1), UNLIT_BRIGHTNESS);
        assert_eq!(flash.brightness(1.6), 4.0);
    }
}
