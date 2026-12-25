//! Headless game simulation shared by the client and (later) the server.
//!
//! Rules (see `docs/PLAN.md` §2.2):
//! - All gameplay runs in `FixedUpdate`; nothing here knows about rendering or devices.
//! - Ships are driven only through the [`input::ShipInput`] component.
//! - Randomness comes from [`rng::SimRng`], seeded per match. Only the authoritative
//!   instance has one: what a client predicts must come out the same after a rollback.
//! - Gameplay only runs during a match ([`match_loop::MatchState::Running`]); the host
//!   (client menus, later the server) starts it.

use avian2d::prelude::*;
use bevy::{
    ecs::schedule::{ScheduleLabel, SingleThreadedExecutor},
    prelude::*,
    state::app::StatesPlugin,
};

use crate::match_loop::MatchState;

pub mod ai;
pub mod arena;
pub mod asteroid;
pub mod asteroid_model;
pub mod beam;
pub mod breakup;
pub mod canister;
pub mod canister_mount;
pub mod clamp;
mod collision;
pub mod collision_assist;
pub mod concealment;
pub mod decoy;
pub mod depot;
pub(crate) mod detour;
pub mod docking;
pub mod drill;
pub mod error_handler;
pub mod explosion;
pub mod extraction_zone;
pub mod fitting;
pub mod flare;
pub mod fog;
pub mod gas;
pub mod geometry;
pub mod grappler;
pub mod grudge;
pub mod guards;
pub mod health;
pub mod hold;
pub mod impact;
pub mod input;
pub mod inventory;
pub mod ionization;
pub mod item;
pub mod light;
pub mod loadout;
mod loadout_fitting;
pub mod machine;
pub mod match_loop;
pub mod material;
pub mod megastructure;
pub mod mine;
pub mod mooring;
pub mod noise;
pub(crate) mod obstacle;
pub mod part_damage;
pub mod pickup;
pub mod price;
pub mod probe;
pub mod procedural_rock;
pub mod rarity;
pub mod rig;
pub mod rng;
pub mod rock_mesh;
pub mod rocket;
pub mod salvage;
pub mod scan;
pub mod scavenger;
pub mod seeker;
pub mod sentry;
pub mod ship;
pub mod ship_collector;
pub mod ship_color;
pub mod ship_end;
pub mod ship_stats;
pub mod slice;
pub mod smoke;
pub mod substance;
pub mod survey;
mod switch;
pub mod synthesizer;
pub mod tally;
pub mod transport;
pub mod tug;
pub mod turn_assist;
pub mod valuable;
pub mod warp_beacon;
pub mod weapon;
pub mod weld;

pub mod prelude {
    pub use crate::SimPlugin;
    pub use crate::SimRole;
    pub use crate::SimSet;
    pub use crate::SimTick;
    pub use crate::ai::{
        AiConfig, AiGoal, AiPilot, AmbushApproach, CircleDirection, Finish, FleeReason, Leanings,
        NextRunConfig, StartingGearOdds, StationaryFighter, Temperament, Weave, spawn_ai_ship,
    };
    pub use crate::asteroid::{Asteroid, AsteroidShape, AsteroidSource, Cut};
    pub use crate::asteroid_model::{AsteroidModel, AsteroidModelId, AsteroidModels};
    pub use crate::beam::{BeamConfig, BeamPull, ThrownBy, TractorBeam};
    pub use crate::breakup::{Breakable, Breakup};
    pub use crate::canister::{Canister, CanisterConfig, CanisterTransfer, Custody};
    pub use crate::canister_mount::{CanisterMounts, MountedCanister};
    pub use crate::clamp::{Clamp, ClampConfig, ClampRefusal, ClampRocks, ClampStage, clamp_spot};
    pub use crate::collision_assist::{CollisionAssist, CollisionAssistConfig};
    pub use crate::concealment::{ConcealmentConfig, Cover, Glow, Optics, Surroundings};
    pub use crate::decoy::{Decoy, DecoyConfig};
    pub use crate::depot::{DepotConfig, DepotGround, DepotRefusal};
    pub use crate::docking::{DockRefusal, DockingConfig, DockingStage, dock_spot};
    pub use crate::drill::{AfterRetracting, Drill, DrillConfig};
    pub use crate::explosion::{Blast, Burst, EmpPulse, Explosion};
    pub use crate::extraction_zone::{ExtractionZone, ExtractionZoneConfig};
    pub use crate::fitting::{Fitting, Module, StockFitting};
    pub use crate::flare::{Flare, FlareConfig};
    pub use crate::fog::{FogBlob, FogCloud, FogConfig, FogKind};
    pub use crate::gas::{GasConfig, GasPlume, GasPocket};
    pub use crate::grappler::{Grappler, GrapplerConfig};
    pub use crate::guards::{
        AttackRole, DataCoreAboard, DataCoreOdds, GuardAlert, GuardArrival, GuardConfig,
        GuardContact, GuardIntel, GuardOrder, GuardPilot, GuardProbe, GuardRole, GuardSchedule,
        GuardScout, GuardScoutConfig, GuardShip, GuardSquad, GuardStageConfig, IntelSource,
        NextGuardAlert, SquadTask, guard_scout_bundle, spawn_guard_probe, spawn_guard_ship,
        spawn_squad_at,
    };
    pub use crate::health::{DamageKind, Health, HitArea, HitZone, HitZones, Shield, ShieldBroken};
    pub use crate::hold::{Hold, HoldConfig, HoldFill, Thing, kilograms};
    pub use crate::impact::ImpactConfig;
    pub use crate::input::{CarriedCanister, InventoryAction, PointHeading, ShipInput, Steering};
    pub use crate::inventory::InventoryConfig;
    pub use crate::ionization::{Ionization, IonizationConfig};
    pub use crate::item::{ItemConfig, ItemKind, ItemUse};
    pub use crate::light::{
        ConeLamp, Contact, ContactKind, Exposure, Glimpse, Lamp, LightConfig, LightSource,
        Observable, Sight, Track,
    };
    pub use crate::loadout::{
        Gear, Haul, LastSegment, Loadout, LoadoutFitting, OwnPart, OwnParts, OwnSegment, TakenIn,
    };
    pub use crate::machine::{
        Machine, MachineAlarm, MachineBodies, MachineBody, MachineConfig, MachineKind, MachineSite,
        MachineSpot, MachineState, MachineTrouble, Owner, PackRefusal, Packing, machine_to_pack,
        makes_itself_known,
    };
    pub use crate::match_loop::{
        MAX_SHIPS, MatchResults, MatchSettings, MatchState, PLAYER_SPAWNS, PlaceWorld,
        RunningMatch, ShipFate, ShipResult, player_name,
    };
    pub use crate::material::{MaterialKind, Materials};
    pub use crate::megastructure::{
        MegastructureConfig, MegastructureLayout, MegastructureSegment, Slab, SlabKind,
    };
    pub use crate::mine::{Mine, MineConfig, MineKind};
    pub use crate::mooring::{BERTHS, Intake, Moorings, MooringsByKind};
    pub use crate::noise::{Noise, NoiseKind, Noises};
    pub use crate::part_damage::{ConditionPercent, DamagedPart, FittedConditions, PartConditions};
    pub use crate::pickup::{Pickup, PickupConfig, PickupState};
    pub use crate::probe::{Probe, ProbeConfig, ProbeKind, ProspectorTask};
    pub use crate::procedural_rock::RockFamily;
    pub use crate::rarity::Rarity;
    pub use crate::rig::{Rig, RigConfig, RigKind, RigRefusal, RigRocks, rig_spot};
    pub use crate::rng::SimRng;
    pub use crate::rock_mesh::RockMesh;
    pub use crate::rocket::RocketConfig;
    pub use crate::salvage::{
        AbandonShip, Derelict, DerelictKind, Salvage, SalvageConfig, SalvageSpot, SpotState,
    };
    pub use crate::scan::{CargoReport, CargoScan, LastScanned, ScanConfig};
    pub use crate::scavenger::{Nest, ScavengerConfig};
    pub use crate::seeker::{Seeker, SeekerConfig};
    pub use crate::sentry::{
        HostileTo, SentriesAtWork, Sentry, SentryConfig, SentryMode, SentryRefusal, sentry_spot,
    };
    pub use crate::ship::{
        Brake, Propulsion, Ship, ShipConfig, ShipControls, ShipInactive, Turret, spawn_ship,
    };
    pub use crate::ship_collector::ShipCollectorConfig;
    pub use crate::ship_color::ShipColor;
    pub use crate::ship_end::{BroughtDown, ShipEnd, ShipEndConfig};
    pub use crate::ship_stats::{CanisterMount, ModuleConfig, PlacedModule, ShipOutput, ShipStats};
    pub use crate::slice::{CrossSection, ShadowCaster, StarFootprint};
    pub use crate::smoke::{Smoke, SmokeConfig};
    pub use crate::substance::{
        DepositKind, HiddenVein, SubstanceConfig, SubstanceDeposit, SubstanceKind, Substances,
    };
    pub use crate::survey::{Find, Finding, Survey};
    pub use crate::synthesizer::{
        IdleCore, SynthesisCore, SynthesisRecipe, Synthesizer, SynthesizerConfig,
        SynthesizerGround, SynthesizerRefusal,
    };
    pub use crate::tally::{Killer, Tally};
    pub use crate::transport::{
        BeaconCharge, CONTAINERS, Container, Course, Lane, Transport, TransportConfig,
        TransportState, WarpOut, WarpOutTraveller,
    };
    pub use crate::tug::{Tug, TugConfig, TugKind, TugTask};
    pub use crate::turn_assist::{HullTurn, TurnAssist, TurnAssistConfig};
    pub use crate::valuable::Valuable;
    pub use crate::weapon::{
        Cannon, CannonConfig, Charge, ChargeCannon, ChargeCannonConfig, GrenadeLauncher,
        GrenadeLauncherConfig, Heat, HitSurface, IonCannon, IonCannonConfig, MiningLaser,
        MiningLaserBeam, MiningLaserConfig, Payload, Projectile, ProjectileHit, ProjectileKind,
        ShotEnded, Weapon, WeaponConfigs, WeaponKind, WeaponReadiness, Weapons,
    };
}

/// Simulation tick rate.
pub const TICK_HZ: f64 = 64.0;

/// Ordering of gameplay systems inside `FixedUpdate`. Physics itself runs afterwards in
/// `FixedPostUpdate` (Avian's default).
///
/// Inside a set, systems that touch the same data are ordered too, so every run (and server
/// and client) steps identically; the `fixed_update_systems_run_in_a_fixed_order` test
/// fails on any pair that isn't.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub enum SimSet {
    /// Validate and prepare per-tick inputs.
    Input,
    /// Ships turn their inputs into forces and actions (flight, firing, items, ...).
    Control,
    /// Hazards react to what the ships did this tick (targeting, steering, firing).
    Hazards,
    /// Tractor beams of ships and hazards act on what they hold.
    Beams,
    /// Move projectiles and detect their hits.
    Projectiles,
    /// Apply damage, emit `Destroyed`.
    Damage,
    /// React to destruction (splitting, ship death), and AI pilots' next runs.
    Destruction,
    /// Everything else (arena, resources, ...).
    Gameplay,
}

/// Simulation tick counter. Timers are expressed in ticks, not seconds, so they line up
/// exactly between server and clients.
#[derive(Resource, Reflect, Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[reflect(Resource)]
pub struct SimTick(pub u64);

#[derive(Default)]
pub struct SimPlugin {
    pub role: SimRole,
}

/// What this simulation instance is responsible for.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum SimRole {
    /// Local game (single player / split screen): authoritative, no netcode.
    #[default]
    Standalone,
    /// Network server: authoritative. The netcode layer owns Position<->Transform
    /// syncing and drives [`SimTick`].
    Server,
    /// Network client: predicts, but never makes decisions the server owns (spawning and
    /// despawning entities, shots aside; where AI pilots' next runs start). Netcode-owned like `Server`.
    Client,
}

impl SimRole {
    /// Spawns the world and makes the decisions clients must not predict.
    pub fn is_authoritative(self) -> bool {
        match self {
            SimRole::Standalone | SimRole::Server => true,
            SimRole::Client => false,
        }
    }

    pub fn is_networked(self) -> bool {
        match self {
            SimRole::Standalone => false,
            SimRole::Server | SimRole::Client => true,
        }
    }
}

/// Run condition for systems that only the authoritative instance may run.
pub fn is_authoritative(role: Res<SimRole>) -> bool {
    role.is_authoritative()
}

/// A tick is hundreds of systems that take microseconds each, so handing them to other
/// threads costs far more than running them, and a client that rolls back runs several ticks
/// per frame. Avian does the same with its schedules, and still spreads its heavy loops over
/// the threads.
fn run_ticks_on_one_thread(app: &mut App) {
    fn on_one_thread(app: &mut App, schedule: impl ScheduleLabel) {
        app.edit_schedule(schedule, |schedule| {
            schedule.set_executor(SingleThreadedExecutor::new());
        });
    }
    on_one_thread(app, FixedFirst);
    on_one_thread(app, FixedPreUpdate);
    on_one_thread(app, FixedUpdate);
    on_one_thread(app, FixedPostUpdate);
    on_one_thread(app, FixedLast);
}

/// Avian stops a slow body where it is when it puts it to sleep, but leaves it its velocity, by
/// which network clients would carry it on for as long as it sleeps. So it loses that too. (The
/// change wakes it once more; at rest it soon sleeps again.)
fn stop_sleeping_bodies(
    trigger: On<Add<Sleeping>>,
    mut bodies: Query<(&mut LinearVelocity, &mut AngularVelocity)>,
) {
    if let Ok((mut linear, mut angular)) = bodies.get_mut(trigger.entity) {
        linear.set_if_neq(LinearVelocity::ZERO);
        angular.set_if_neq(AngularVelocity::ZERO);
    }
}

impl Plugin for SimPlugin {
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<StatesPlugin>() {
            app.add_plugins(StatesPlugin);
        }
        if self.role.is_networked() {
            app.add_plugins(
                PhysicsPlugins::default()
                    .build()
                    .disable::<PhysicsTransformPlugin>()
                    .disable::<PhysicsInterpolationPlugin>(),
            );
        } else {
            app.add_plugins(
                PhysicsPlugins::default().set(PhysicsInterpolationPlugin::interpolate_all()),
            )
            .add_systems(
                FixedFirst,
                (|mut tick: ResMut<SimTick>| tick.0 += 1).run_if(in_state(MatchState::Running)),
            );
        }
        run_ticks_on_one_thread(app);
        app.insert_resource(self.role)
            .insert_resource(Gravity(Vec2::ZERO))
            .add_observer(stop_sleeping_bodies.run_if(is_authoritative))
            .insert_resource(Time::<Fixed>::from_hz(TICK_HZ))
            .configure_sets(
                FixedUpdate,
                (
                    SimSet::Input,
                    SimSet::Control,
                    SimSet::Hazards,
                    SimSet::Beams,
                    SimSet::Projectiles,
                    SimSet::Damage,
                    SimSet::Destruction,
                    SimSet::Gameplay,
                )
                    .chain()
                    .run_if(in_state(MatchState::Running)),
            )
            .init_resource::<SimTick>()
            .register_type::<SimTick>()
            .add_plugins((
                input::plugin,
                (health::plugin, part_damage::plugin, breakup::plugin),
                impact::plugin,
                (ship::plugin, ship_end::plugin),
                weapon::plugin,
                beam::plugin,
                asteroid::plugin,
                (substance::plugin, gas::plugin, survey::plugin),
                (
                    canister::plugin,
                    canister_mount::plugin,
                    (clamp::plugin, drill::plugin),
                    (
                        machine::plugin,
                        rig::plugin,
                        mooring::plugin,
                        depot::plugin,
                        synthesizer::plugin,
                    ),
                ),
                (transport::plugin, docking::plugin, extraction_zone::plugin),
                // Hazards.
                (
                    mine::plugin,
                    seeker::plugin,
                    (sentry::plugin, grudge::plugin),
                    grappler::plugin,
                    (tug::plugin, scavenger::plugin, ship_collector::plugin),
                    explosion::plugin,
                ),
                (light::plugin, concealment::plugin, slice::plugin),
                (ai::plugin, guards::plugin),
                arena::plugin,
                match_loop::plugin,
            ))
            .add_plugins((
                item::plugin,
                (hold::plugin, material::plugin),
                inventory::plugin,
                pickup::plugin,
                salvage::plugin,
                weld::plugin,
                noise::plugin,
                probe::plugin,
                rocket::plugin,
                (flare::plugin, decoy::plugin, smoke::plugin),
                (loadout::plugin, ship_color::plugin),
                (tally::plugin, warp_beacon::plugin),
                (ionization::plugin, scan::plugin),
                fog::plugin,
                megastructure::plugin,
            ));
    }
}
