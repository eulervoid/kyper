//! Proximity sound (PLAN §7.5). Presentation only: it plays from the client's own state.
//! The sim's [`Noises`] are for the AI, but share the hearing ranges, so bots hear what
//! players hear.
//!
//! Every sound plays where it happens and is heard from the nearest local ship (each
//! local ship carries a listener; `bevy_seedling` mixes each sound against the closest
//! one), panned by where it is on screen and fading out linearly to silence at its
//! hearing range. Sight doesn't matter: a ship hiding in a shadow can't be seen but can
//! be heard, so hiding means going quiet as well as dark.
//!
//! The engines are synthesized live, each by a node of its own ([`thruster`]); the other
//! loops are synthesized at startup ([`synth`]), at the output's sample rate. One-shots play recordings
//! ([`SoundFile`]): cuts from the free Sonniss #GameAudioGDC bundles
//! (`assets/sounds/sonniss`, see its `License.txt`), and placeholders from Kenney's CC0
//! Sci-Fi Sounds (`assets/sounds/kenney`) for the rest.
//!
//! The sound goes silent while virtual time is paused (the in-match menu pausing a local
//! match): the engines are live nodes, which pausing the sample players wouldn't stop.

mod output;
mod synth;
mod thruster;

use std::num::NonZeroUsize;

use avian2d::prelude::{Collisions, PhysicsSystems, Position};
use bevy::{
    ecs::{entity::EntityHashMap, query::QueryData, system::SystemParam},
    prelude::*,
};
use bevy_seedling::{
    context::SampleRate,
    firewheel::{
        dsp::distance_attenuation::{DistanceAttenuation, DistanceModel},
        sample_resource::InterleavedResourceF32,
    },
    prelude::*,
};
use kyper_sim::{
    TICK_HZ, breakup::BREAKUP_HEARING_RANGE, health::Health, impact::PreStepVelocity, prelude::*,
    seeker::Seeker,
};

use lightyear::prelude::ConfirmedHistory;

use crate::{
    GameState, LocalShip,
    base_station::StationNews,
    camera::PlayerView,
    cargo_scan::ScanNews,
    confirmed::confirmed_state,
    discovery::{HatchDiscovered, detect_discoveries},
    docking::{DockingStep, DockingStepped},
    emp::EnginesSlowed,
    hit::{DamageLayer, ShotLanded, UnseenBoltDamage, detect_landed_shots},
    mining::RigPressed,
    prospecting::{ProspectorFound, tell_finds},
    ram::RamHit,
    rock_dust::CrumbledRock,
    shield::ShieldImpact,
    ship_breakdown::BreakdownBurst,
    shot::ShotFired,
    synthesizer::SubstanceFused,
    warp::{OPENING_SECS, RiftOpens, RiftPassed, WarpTraveller},
};
use output::{AudioOutput, has_output};
use thruster::ThrusterNode;

/// Sounds closer than this (m) play at full volume.
const FULL_VOLUME_DISTANCE: f32 = 4.0;

pub fn plugin(app: &mut App) {
    app.add_plugins((SeedlingPlugins, output::plugin))
        .register_node::<ThrusterNode>()
        .add_systems(
            Startup,
            (
                spawn_pools,
                load_sound_files,
                load_discovery_sounds,
                load_station_sounds,
            ),
        )
        .add_systems(
            Update,
            synthesize_samples
                .run_if(has_output)
                .run_if(not(resource_exists::<SoundSamples>)),
        )
        .add_systems(
            Update,
            (
                (start_and_stop_loops, drive_loops).chain(),
                play_landed_shots,
                play_shield_impacts,
                play_ram_hits,
                play_health_hits.after(detect_landed_shots),
                play_container_breaches,
                play_sim_explosions,
                (
                    play_breakups,
                    play_breakdown_bursts,
                    // As the dust is shown: not for the rocks that go with the match or the
                    // ships.
                    play_crumbling_rocks
                        .run_if(in_state(MatchState::Running))
                        .run_if(any_with_component::<LocalShip>),
                ),
                (play_tug_spotting, play_moorings),
                (
                    play_mine_arming,
                    play_discoveries.after(detect_discoveries).after(tell_finds),
                    play_common_finds.after(tell_finds),
                    play_prospector_scans,
                ),
                play_track_chirps,
                (play_scan_news, play_slowed_engines, play_station_news),
                (
                    play_guard_flankers,
                    play_guard_probe_finds,
                    play_scout_signals,
                ),
                (
                    play_gathering_space,
                    play_torn_space,
                    play_docking_steps,
                    (play_rig_presses, play_fused_substances),
                ),
                mute_while_paused,
            ),
        )
        .add_systems(FixedPostUpdate, play_rock_bumps.after(PhysicsSystems::Last))
        .add_systems(PostUpdate, follow_ships.after(TransformSystems::Propagate))
        .add_observer(add_listener)
        .add_observer(play_shot)
        .add_observer(play_ship_end);
}

/// Mutes the main bus while virtual time is paused, and gives it its volume back after.
fn mute_while_paused(
    time: Res<Time<Virtual>>,
    mut main_bus: Query<&mut VolumeNode, With<MainBus>>,
    mut volume_before_pause: Local<Option<Volume>>,
) {
    for mut bus in &mut main_bus {
        match (time.is_paused(), *volume_before_pause) {
            (true, None) => {
                *volume_before_pause = Some(std::mem::replace(&mut bus.volume, Volume::SILENT))
            }
            (false, Some(volume)) => {
                bus.volume = volume;
                *volume_before_pause = None;
            }
            (true, Some(_)) | (false, None) => {}
        }
    }
}

/// How loud a sound is at its source, and how far away it can still be heard.
struct Mix {
    volume: f32,
    /// Distance (m) at which it has faded to silence.
    hearing_range: f32,
}

impl Mix {
    fn spatial(&self, level: f32) -> SpatialBasicNode {
        SpatialBasicNode {
            volume: Volume::Linear(self.volume * level),
            distance_attenuation: DistanceAttenuation {
                distance_model: DistanceModel::Linear,
                reference_distance: FULL_VOLUME_DISTANCE,
                max_distance: self.hearing_range,
                ..default()
            },
            ..default()
        }
    }
}

/// A sound that plays while its source works and is within hearing range of some
/// [`Ears`], as loud as the source works. It holds a voice only then: a loop that falls
/// quiet gives its voice back.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
enum LoopSound {
    /// A ship's thrusters: a [`ThrusterNode`] of its own, into a spatial node.
    Engine,
    /// A synthesized sample, looped by a sampler from [`LoopPool`].
    Sampled(SampledLoop),
}

impl LoopSound {
    const ALL: [Self; 7] = [
        Self::Engine,
        Self::Sampled(SampledLoop::TractorBeam),
        Self::Sampled(SampledLoop::MiningLaser),
        Self::Sampled(SampledLoop::SeekerWhine),
        Self::Sampled(SampledLoop::Drill),
        Self::Sampled(SampledLoop::Winches),
        Self::Sampled(SampledLoop::Synthesis),
    ];

    fn mix(self) -> Mix {
        match self {
            // Its full burn is mostly below 300 Hz, so it needs more level than the
            // one-shots to be heard, but a constant burn soon gets tiring above the rest.
            Self::Engine => Mix {
                volume: 0.3,
                hearing_range: NoiseKind::Engine.hearing_range(),
            },
            Self::Sampled(SampledLoop::TractorBeam) => Mix {
                volume: 0.35,
                hearing_range: NoiseKind::TractorBeam.hearing_range(),
            },
            Self::Sampled(SampledLoop::MiningLaser) => Mix {
                volume: 0.3,
                hearing_range: NoiseKind::MiningLaser.hearing_range(),
            },
            Self::Sampled(SampledLoop::SeekerWhine) => Mix {
                volume: 0.4,
                hearing_range: 35.0,
            },
            Self::Sampled(SampledLoop::Drill) => Mix {
                volume: 0.45,
                hearing_range: NoiseKind::Drill.hearing_range(),
            },
            Self::Sampled(SampledLoop::Winches) => Mix {
                volume: 0.35,
                hearing_range: NoiseKind::Winches.hearing_range(),
            },
            Self::Sampled(SampledLoop::Synthesis) => Mix {
                volume: 0.6,
                hearing_range: NoiseKind::Synthesis.hearing_range(),
            },
        }
    }
}

/// A loop played from a sample synthesized at startup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SampledLoop {
    /// A ship's, grappler's or tug's tractor beam.
    TractorBeam,
    /// A ship's mining laser, while its beam is on.
    MiningLaser,
    /// A seeker homing in.
    SeekerWhine,
    /// A ship's drill or a mining rig at work.
    Drill,
    /// A canister depot at work.
    Winches,
    /// A synthesizer making substance.
    Synthesis,
}

impl SampledLoop {
    const ALL: [Self; 6] = [
        Self::TractorBeam,
        Self::MiningLaser,
        Self::SeekerWhine,
        Self::Drill,
        Self::Winches,
        Self::Synthesis,
    ];

    /// The sample, mono.
    fn synthesize(self, rate: u32) -> Vec<f32> {
        match self {
            Self::TractorBeam => synth::tractor_beam(rate),
            Self::MiningLaser => synth::mining_laser(rate),
            Self::SeekerWhine => synth::seeker_whine(rate),
            Self::Drill => synth::drill(rate),
            Self::Winches => synth::winches(rate),
            Self::Synthesis => synth::synthesis(rate),
        }
    }
}

/// A recorded one-shot sound, in a few variations.
#[derive(Clone, Copy, Debug)]
enum SoundFile {
    Shot,
    /// A charge cannon's shot.
    ChargedShot,
    /// A grenade launcher's shell leaving the barrel.
    LauncherShot,
    /// An ion cannon's shot.
    IonShot,
    /// The engines of a ship losing power to an ion shot.
    EnginesSlowed,
    /// A local ship's cargo scan is done.
    ScanFinished,
    /// A local ship's cargo was scanned.
    CargoScanned,
    /// A cannon's bolt landing on a shield, a hull and rock.
    ShieldImpact,
    HullImpact,
    RockImpact,
    /// A bump or a blast on a shield.
    ShieldHit,
    ShieldBreak,
    /// Anything but a bolt hitting a ship's hull, or anything else with health that isn't rock.
    HullHit,
    /// A hard knock or a blast chipping an asteroid.
    RockHit,
    /// An asteroid knocking into something.
    RockBump,
    /// A ram bow connecting: a deep clang of armour.
    RamHit,
    Explosion,
    /// Something small and built breaking up.
    Breakup,
    /// The hull of a ship cracking as it goes dead.
    ShipBreakdown,
    /// A mine noticing a ship and arming.
    MineArmed,
    /// A tug spotting loot and setting off for it.
    ScavengerSpots,
    /// Space gathering for a warp, for [`OPENING_SECS`].
    SpaceGathering,
    SpaceTearing,
    /// A transport's docking arms unfolding, reaching or folding.
    DockingArms,
    /// Gas blown off as the docking arms unlock, grip and seat a ship.
    DockingGas,
    /// Docking claws or a berth's clamps closing on a hull.
    DockingClamps,
    /// A compressing rig's jaws slamming shut on a unit of substance.
    RigPress,
    /// A synthesizer's core finishing a unit of substance.
    SubstanceFused,
}

impl SoundFile {
    const ALL: [Self; 28] = [
        Self::Shot,
        Self::ChargedShot,
        Self::LauncherShot,
        Self::IonShot,
        Self::EnginesSlowed,
        Self::ScanFinished,
        Self::CargoScanned,
        Self::ShieldImpact,
        Self::HullImpact,
        Self::RockImpact,
        Self::ShieldHit,
        Self::ShieldBreak,
        Self::HullHit,
        Self::RockHit,
        Self::RockBump,
        Self::RamHit,
        Self::Explosion,
        Self::Breakup,
        Self::ShipBreakdown,
        Self::MineArmed,
        Self::ScavengerSpots,
        Self::SpaceGathering,
        Self::SpaceTearing,
        Self::DockingArms,
        Self::DockingGas,
        Self::DockingClamps,
        Self::RigPress,
        Self::SubstanceFused,
    ];

    /// The files' path in `assets/sounds`, before the variation's number, and how many
    /// variations there are.
    fn files(self) -> (&'static str, usize) {
        match self {
            Self::Shot => ("sonniss/laser", 1),
            Self::ChargedShot => ("kenney/laserLarge", 5),
            // A placeholder: the rock hits, played slow, make a muffled thump.
            Self::LauncherShot => ("sonniss/rock_hit", 7),
            Self::ShieldImpact => ("sonniss/shield_impact", 5),
            Self::HullImpact => ("sonniss/hull_impact", 5),
            Self::ShieldHit => ("sonniss/shield_hit", 1),
            Self::ShieldBreak => ("sonniss/shield_break", 1),
            // Ram hits and clamps play the metal impacts slow and loud, break-ups in between.
            Self::HullHit
            | Self::RamHit
            | Self::Breakup
            | Self::ShipBreakdown
            | Self::DockingClamps => ("kenney/impactMetal", 5),
            // Single hits cut from one recording of rocks landing; a bump plays them slower.
            Self::RockHit | Self::RockBump | Self::RockImpact => ("sonniss/rock_hit", 7),
            Self::Explosion => ("sonniss/explosion", 1),
            Self::MineArmed => ("sonniss/mine_armed", 1),
            Self::ScavengerSpots => ("sonniss/scavenger_spots", 1),
            // `tools/sound/one_shots.py` makes these.
            Self::IonShot => ("kyper/ion_shot", 1),
            Self::EnginesSlowed => ("kyper/engines_slowed", 1),
            Self::ScanFinished => ("kyper/scan_finished", 1),
            Self::CargoScanned => ("kyper/cargo_scanned", 1),
            Self::SpaceGathering => ("kyper/warp_gather", 1),
            Self::SpaceTearing => ("kyper/warp_tear", 1),
            Self::DockingArms => ("kyper/arms_move", 1),
            Self::DockingGas => ("kyper/gas_hiss", 1),
            Self::RigPress => ("kyper/press_slam", 1),
            Self::SubstanceFused => ("kyper/substance_fused", 1),
        }
    }

    /// The recordings peak close to full scale (the Sonniss cuts at -3 dB), so most sit
    /// well below 1 here.
    fn mix(self) -> Mix {
        match self {
            // Denser and longer than Kenney's: as loud a shot as theirs at 0.5.
            Self::Shot => Mix {
                volume: 0.2,
                hearing_range: NoiseKind::Shot.hearing_range(),
            },
            Self::ChargedShot => Mix {
                volume: 0.6,
                hearing_range: 80.0,
            },
            Self::LauncherShot => Mix {
                volume: 0.9,
                hearing_range: NoiseKind::Shot.hearing_range(),
            },
            Self::IonShot => Mix {
                volume: 0.4,
                hearing_range: NoiseKind::Shot.hearing_range(),
            },
            Self::EnginesSlowed => Mix {
                volume: 0.5,
                hearing_range: 45.0,
            },
            // For the ear of its own pilot.
            Self::ScanFinished | Self::CargoScanned => Mix {
                volume: 0.4,
                hearing_range: 15.0,
            },
            // At the source all three about as loud as a shot or a little louder, so that the
            // shooter hears them land at a distance; the recordings of rocks are quiet.
            Self::ShieldImpact => Mix {
                volume: 0.7,
                hearing_range: NoiseKind::Shot.hearing_range(),
            },
            Self::HullImpact => Mix {
                volume: 0.8,
                hearing_range: NoiseKind::Shot.hearing_range(),
            },
            Self::RockImpact => Mix {
                volume: 1.6,
                hearing_range: NoiseKind::Shot.hearing_range(),
            },
            // Hits come in bursts: a burst sits a little under one of shots or hull hits.
            Self::ShieldHit => Mix {
                volume: 0.25,
                hearing_range: 40.0,
            },
            Self::ShieldBreak => Mix {
                volume: 0.45,
                hearing_range: NoiseKind::ShieldBreak.hearing_range(),
            },
            Self::HullHit => Mix {
                volume: 0.5,
                hearing_range: 45.0,
            },
            Self::RockHit => Mix {
                volume: 0.5,
                hearing_range: 45.0,
            },
            Self::RockBump => Mix {
                volume: 0.7,
                hearing_range: 50.0,
            },
            Self::RamHit => Mix {
                volume: 1.0,
                hearing_range: 60.0,
            },
            Self::Explosion => Mix {
                volume: 0.7,
                hearing_range: NoiseKind::Explosion.hearing_range(),
            },
            Self::Breakup => Mix {
                volume: 0.8,
                hearing_range: BREAKUP_HEARING_RANGE,
            },
            Self::ShipBreakdown => Mix {
                volume: 1.0,
                hearing_range: NoiseKind::ShipBreakdown.hearing_range(),
            },
            Self::MineArmed => Mix {
                volume: 0.3,
                hearing_range: 35.0,
            },
            Self::ScavengerSpots => Mix {
                volume: 0.3,
                hearing_range: 35.0,
            },
            Self::SpaceGathering => Mix {
                volume: 0.5,
                hearing_range: 80.0,
            },
            // As far as an explosion.
            Self::SpaceTearing => Mix {
                volume: 0.8,
                hearing_range: NoiseKind::Explosion.hearing_range(),
            },
            Self::DockingArms => Mix {
                volume: 0.18,
                hearing_range: 40.0,
            },
            Self::DockingGas => Mix {
                volume: 0.35,
                hearing_range: 40.0,
            },
            // Over the rig's own grinding, as far as that is heard.
            Self::RigPress => Mix {
                volume: 0.7,
                hearing_range: NoiseKind::Drill.hearing_range(),
            },
            // Over the station's own hum.
            Self::SubstanceFused => Mix {
                volume: 0.7,
                hearing_range: NoiseKind::Synthesis.hearing_range(),
            },
            Self::DockingClamps => Mix {
                volume: 0.9,
                hearing_range: 50.0,
            },
        }
    }
}

/// How one sound plays: which variation, how loud (`0..=1` of its mix) and how fast.
struct Playing {
    seed: u64,
    level: f32,
    speed: f64,
}

impl Playing {
    fn new(seed: u64) -> Self {
        Self {
            seed,
            level: 1.0,
            speed: 1.0,
        }
    }

    fn level(self, level: f32) -> Self {
        Self { level, ..self }
    }

    fn speed(self, speed: f64) -> Self {
        Self { speed, ..self }
    }
}

/// Loops and one-shots play in separate pools, so the loops, which hold their sampler
/// for as long as their source is heard, never crowd out a shot or an explosion.
#[derive(PoolLabel, Debug, Clone, PartialEq, Eq, Hash)]
struct LoopPool;

#[derive(PoolLabel, Debug, Clone, PartialEq, Eq, Hash)]
struct OneShotPool;

/// The sounds that aren't in the world but for one player's ears: discoveries and the station's.
#[derive(PoolLabel, Debug, Clone, PartialEq, Eq, Hash)]
struct PersonalPool;

fn spawn_pools(mut commands: Commands) {
    commands.spawn((
        SamplerPool(PersonalPool),
        PoolSize(2..=4),
        sample_effects![VolumePanNode::default()],
    ));
    commands.spawn((
        SamplerPool(LoopPool),
        PoolSize(16..=64),
        sample_effects![SpatialBasicNode::default()],
    ));
    commands.spawn((
        SamplerPool(OneShotPool),
        PoolSize(16..=32),
        sample_effects![SpatialBasicNode::default()],
    ));
}

/// The synthesized loops, indexed like `SampledLoop::ALL`. Absent until there is an audio
/// output, as they are made at its sample rate.
#[derive(Resource)]
struct SoundSamples {
    loops: Vec<Handle<AudioSample>>,
}

impl SoundSamples {
    fn looped(&self, sound: SampledLoop) -> Handle<AudioSample> {
        self.loops[sound as usize].clone()
    }
}

fn synthesize_samples(
    sample_rate: Res<SampleRate>,
    mut samples: ResMut<Assets<AudioSample>>,
    mut commands: Commands,
) {
    let hertz = sample_rate.get();
    let loops = SampledLoop::ALL.map(|sound| {
        let resource = InterleavedResourceF32 {
            data: sound.synthesize(hertz.get()),
            channels: NonZeroUsize::MIN,
            sample_rate: Some(hertz),
        };
        samples.add(AudioSample::new(resource, hertz))
    });
    commands.insert_resource(SoundSamples {
        loops: loops.into(),
    });
}

/// The recorded sounds, loaded at startup: the variations of each, indexed like
/// `SoundFile::ALL`.
#[derive(Resource)]
struct SoundFiles(Vec<Vec<Handle<AudioSample>>>);

fn load_sound_files(assets: Res<AssetServer>, mut commands: Commands) {
    let files = SoundFile::ALL.map(|file| {
        let (path, variations) = file.files();
        (0..variations)
            .map(|index| assets.load(format!("sounds/{path}_{index:03}.ogg")))
            .collect()
    });
    commands.insert_resource(SoundFiles(files.into()));
}

/// The sounds of finding something in a hatch, richer the rarer it is: made by
/// `tools/sound/one_shots.py`.
#[derive(Resource)]
struct DiscoverySounds {
    rare: Handle<AudioSample>,
    exotic: Handle<AudioSample>,
    legendary: Handle<AudioSample>,
}

fn load_discovery_sounds(assets: Res<AssetServer>, mut commands: Commands) {
    let load = |class: &str| assets.load(format!("sounds/kyper/discovery_{class}_000.ogg"));
    commands.insert_resource(DiscoverySounds {
        rare: load("rare"),
        exotic: load("exotic"),
        legendary: load("legendary"),
    });
}

const DISCOVERY_VOLUME: f32 = 0.45;
/// How far to its player's side of a split screen a discovery sounds (0..1), so that the two
/// can tell whose it is.
const DISCOVERY_PAN: f32 = 0.6;

/// Plays what a local player discovered, for them: as loud wherever their ship flies meanwhile.
/// Silent without an audio output.
fn play_discoveries(
    mut hatches: MessageReader<HatchDiscovered>,
    mut prospector_finds: MessageReader<ProspectorFound>,
    sounds: Res<DiscoverySounds>,
    output: Res<AudioOutput>,
    views: Query<&PlayerView>,
    mut commands: Commands,
) {
    if !output.is_playing() {
        hatches.clear();
        prospector_finds.clear();
        return;
    }
    let in_hatches = hatches.read().map(|hatch| (hatch.ship, hatch.class));
    let in_rocks = prospector_finds
        .read()
        .map(|find| (find.ship, Thing::Substance(find.kind).rarity()));
    for (ship, class) in in_hatches.chain(in_rocks) {
        let sample = match class {
            // In a hatch never told, in a rock it chirps ([`play_common_finds`]).
            Rarity::Common => continue,
            Rarity::Rare => &sounds.rare,
            Rarity::Exotic => &sounds.exotic,
            Rarity::Legendary => &sounds.legendary,
        };
        let Some(view) = views.iter().find(|view| view.ship == ship) else {
            continue;
        };
        let pan = match (views.iter().len(), view.index) {
            (..=1, _) => 0.0,
            (_, 0) => -DISCOVERY_PAN,
            (..) => DISCOVERY_PAN,
        };
        commands.spawn((
            Name::new("Discovery sound"),
            PersonalPool,
            SamplePlayer::new(sample.clone()),
            sample_effects![VolumePanNode {
                volume: Volume::Linear(DISCOVERY_VOLUME),
                pan,
                ..default()
            }],
        ));
    }
}

/// The sounds of the station at work, as long as the drawing takes to print
/// (`base_station::station_tab`): made by `tools/sound/one_shots.py`.
#[derive(Resource)]
struct StationSounds {
    made: Handle<AudioSample>,
    fabricator_raised: Handle<AudioSample>,
    /// Each ends in the discovery's sound of the class.
    decoded_rare: Handle<AudioSample>,
    decoded_exotic: Handle<AudioSample>,
    decoded_legendary: Handle<AudioSample>,
}

fn load_station_sounds(assets: Res<AssetServer>, mut commands: Commands) {
    let load = |name: &str| assets.load(format!("sounds/kyper/{name}_000.ogg"));
    commands.insert_resource(StationSounds {
        made: load("station_made"),
        fabricator_raised: load("fabricator_raised"),
        decoded_rare: load("decoded_rare"),
        decoded_exotic: load("decoded_exotic"),
        decoded_legendary: load("decoded_legendary"),
    });
}

/// Plays what the shown player's station did. Silent without an audio output.
fn play_station_news(
    mut news: MessageReader<StationNews>,
    sounds: Res<StationSounds>,
    output: Res<AudioOutput>,
    mut commands: Commands,
) {
    for &news in news.read() {
        if !output.is_playing() {
            continue;
        }
        let sample = match news {
            StationNews::Made(_) => &sounds.made,
            StationNews::FabricatorRaised(..) => &sounds.fabricator_raised,
            StationNews::Decoded(thing) => match thing.rarity() {
                // There are no common data cores.
                Rarity::Common | Rarity::Rare => &sounds.decoded_rare,
                Rarity::Exotic => &sounds.decoded_exotic,
                Rarity::Legendary => &sounds.decoded_legendary,
            },
        };
        commands.spawn((
            Name::new("Station sound"),
            PersonalPool,
            SamplePlayer::new(sample.clone()),
            sample_effects![VolumePanNode {
                volume: Volume::Linear(DISCOVERY_VOLUME),
                ..default()
            }],
        ));
    }
}

/// The ears of a local ship. A separate entity, so it doesn't turn with the hull: left
/// and right stay left and right on screen.
#[derive(Component)]
struct Ears {
    ship: Entity,
}

fn add_listener(add: On<Add<LocalShip>>, mut commands: Commands) {
    commands.spawn((
        Name::new("Ears"),
        Ears { ship: add.entity },
        SpatialListener2D,
        Transform::default(),
        DespawnOnExit(GameState::Match),
    ));
}

/// Puts the ears where their ship is drawn, after transforms propagate and before the
/// spatial nodes are placed (in `Last`). Drawn, not simulated: the ship's own sounds hang
/// off its interpolated transform, and an offset of even a few centimetres between them
/// and the ears pans them fully to one side, in whichever direction it points.
fn follow_ships(
    mut ears: Query<(&Ears, &mut Transform, &mut GlobalTransform)>,
    ships: Query<&GlobalTransform, Without<Ears>>,
) {
    for (ears, mut transform, mut global) in &mut ears {
        if let Ok(ship) = ships.get(ears.ship) {
            transform.translation = ship.translation();
            *global = GlobalTransform::from_translation(ship.translation());
        }
    }
}

/// Whether any local ship hears what sounds at `at` to `hearing_range` (m).
fn in_earshot(ears: &Query<&Transform, With<Ears>>, at: Vec2, hearing_range: f32) -> bool {
    ears.iter()
        .any(|ears| ears.translation.truncate().distance(at) < hearing_range)
}

/// How long (s) a loop that fell quiet keeps its voice, so the thrusters' release rings
/// out and a source that flickers on and off doesn't restart its loop every time.
const LOOP_HOLD: f32 = 1.0;

/// How long (s) a loop has been quiet, or out of hearing range.
#[derive(Component, Default)]
struct QuietFor(f32);

/// How hard a loop's source is working: its volume (`0..=1`) and playback speed.
struct Intensity {
    level: f32,
    speed: f64,
}

impl Intensity {
    const SILENT: Self = Self {
        level: 0.0,
        speed: 1.0,
    };
}

/// What can make a loop sound.
#[derive(QueryData)]
struct LoopSource {
    position: &'static Position,
    propulsion: Option<&'static Propulsion>,
    beam: Option<&'static TractorBeam>,
    weapons: Option<&'static Weapons>,
    input: Option<&'static ShipInput>,
    seeker: Option<&'static Seeker>,
    clamp: Option<&'static Clamp>,
    machine: Option<&'static Machine>,
    synthesizer: Option<&'static Synthesizer>,
    inactive: Has<ShipInactive>,
}

impl LoopSourceItem<'_, '_> {
    /// How hard the source works the part that makes `sound`, if it has one.
    fn intensity(&self, sound: LoopSound) -> Option<Intensity> {
        let intensity = match sound {
            LoopSound::Engine => self.propulsion.map(|propulsion| Intensity {
                level: thrust(propulsion),
                speed: 1.0,
            }),
            LoopSound::Sampled(SampledLoop::TractorBeam) => self.beam.map(beam_intensity),
            LoopSound::Sampled(SampledLoop::MiningLaser) => {
                let (weapons, input) = self.weapons.zip(self.input)?;
                Some(Intensity {
                    level: if weapons.fires_mining_laser(input) {
                        1.0
                    } else {
                        0.0
                    },
                    speed: 1.0,
                })
            }
            LoopSound::Sampled(SampledLoop::SeekerWhine) => self.seeker.map(seeker_intensity),
            LoopSound::Sampled(SampledLoop::Drill) => match (self.clamp, self.machine) {
                (Some(clamp), _) => Some(drill_intensity(clamp.drill())),
                (None, Some(machine)) => match machine.kind {
                    MachineKind::Rig(kind) => Some(rig_intensity(kind, &machine.state)),
                    MachineKind::CanisterDepot | MachineKind::Synthesizer | MachineKind::Sentry => {
                        None
                    }
                },
                (None, None) => None,
            },
            LoopSound::Sampled(SampledLoop::Winches) => {
                self.machine.and_then(|machine| match machine.kind {
                    MachineKind::CanisterDepot => Some(Intensity {
                        level: if machine.is_working() { 1.0 } else { 0.0 },
                        speed: 1.0,
                    }),
                    MachineKind::Rig(_) | MachineKind::Synthesizer | MachineKind::Sentry => None,
                })
            }
            LoopSound::Sampled(SampledLoop::Synthesis) => {
                let (machine, synthesizer) = self.machine.zip(self.synthesizer)?;
                Some(Intensity {
                    level: if makes_itself_known(machine, Some(synthesizer)) {
                        1.0
                    } else {
                        0.0
                    },
                    speed: 1.0,
                })
            }
        }?;
        Some(if self.inactive {
            Intensity::SILENT
        } else {
            intensity
        })
    }
}

/// Thrust below this is silent, as its flames don't show (`thruster::MIN_LEVEL`).
const QUIETEST_THRUST: f32 = 0.04;

/// How hard a ship's thrusters are working, `0..=1`: turning on the spot takes half as much.
///
/// Thrust up to [`QUIETEST_THRUST`] counts as none, and the rest is stretched back over
/// `0..=1`, so the sound still starts from silence. The turn controller settles a spin
/// for a few seconds after the ship stops thrusting, never quite to zero, and the hiss is
/// loud even at a few percent: without the floor, an idle ship hisses and holds its voice.
fn thrust(propulsion: &Propulsion) -> f32 {
    let working = (propulsion.linear.length() + 0.5 * propulsion.angular.abs()).min(1.0);
    ((working - QUIETEST_THRUST) / (1.0 - QUIETEST_THRUST)).max(0.0)
}

fn beam_intensity(beam: &TractorBeam) -> Intensity {
    match *beam {
        TractorBeam::Idle | TractorBeam::Broken => Intensity::SILENT,
        TractorBeam::Searching { .. } => Intensity {
            level: 0.7,
            speed: 1.0,
        },
        TractorBeam::Attached { tension, .. } => Intensity {
            level: 0.7 + 0.3 * tension,
            speed: 1.0 + 0.3 * tension as f64,
        },
    }
}

fn seeker_intensity(seeker: &Seeker) -> Intensity {
    match seeker {
        Seeker::Hunting { .. } => Intensity {
            level: 1.0,
            speed: 1.0,
        },
        // Lower and quieter: it is looking, not closing in.
        Seeker::Searching { .. } => Intensity {
            level: 0.6,
            speed: 0.8,
        },
        Seeker::Drifting { .. } | Seeker::Spent => Intensity::SILENT,
    }
}

fn drill_intensity(drill: Drill) -> Intensity {
    match drill {
        Drill::Idle => Intensity::SILENT,
        Drill::Drilling { .. } => Intensity {
            level: 1.0,
            speed: 1.0,
        },
        // Spinning down.
        Drill::Retracting { .. } => Intensity {
            level: 0.6,
            speed: 0.75,
        },
    }
}

/// How loud and fast a drilling rig grinds: slower and deeper than a ship's drill, a compressing
/// one deeper still.
fn rig_intensity(kind: RigKind, state: &MachineState) -> Intensity {
    match (kind, state) {
        (RigKind::Mining, MachineState::OnRock { .. }) => Intensity {
            level: 0.8,
            speed: 0.8,
        },
        (RigKind::Compressing, MachineState::OnRock { .. }) => Intensity {
            level: 0.8,
            speed: 0.65,
        },
        (RigKind::Mining | RigKind::Compressing, MachineState::Floating | MachineState::Loose) => {
            Intensity::SILENT
        }
    }
}

/// Starts each loop when its source becomes audible, and stops it once it has been quiet
/// for [`LOOP_HOLD`]. Without an audio output, it leaves them as they are.
fn start_and_stop_loops(
    sources: Query<(Entity, LoopSource, Option<&Children>)>,
    mut loops: Query<(&LoopSound, &mut QuietFor)>,
    ears: Query<&Transform, With<Ears>>,
    samples: Option<Res<SoundSamples>>,
    output: Res<AudioOutput>,
    time: Res<Time>,
    mut commands: Commands,
) {
    let Some(samples) = samples.filter(|_| output.is_playing()) else {
        return;
    };
    for (source, state, children) in &sources {
        for sound in LoopSound::ALL {
            let Some(intensity) = state.intensity(sound) else {
                continue;
            };
            let audible = intensity.level > 0.0
                && in_earshot(&ears, state.position.0, sound.mix().hearing_range);
            let playing = children
                .into_iter()
                .flatten()
                .find(|&&child| loops.get(child).is_ok_and(|(&playing, _)| playing == sound));
            match (playing, audible) {
                (None, true) => spawn_loop(&mut commands, &samples, source, sound, &intensity),
                (None, false) => {}
                (Some(&voice), true) => loops.get_mut(voice).expect("found above").1.0 = 0.0,
                (Some(&voice), false) => {
                    let mut quiet_for = loops.get_mut(voice).expect("found above").1;
                    quiet_for.0 += time.delta_secs();
                    if quiet_for.0 >= LOOP_HOLD {
                        commands.entity(voice).despawn();
                    }
                }
            }
        }
    }
}

/// Starts `sound` as a child of `source`, so it plays where the source is and stops with it.
fn spawn_loop(
    commands: &mut Commands,
    samples: &SoundSamples,
    source: Entity,
    sound: LoopSound,
    intensity: &Intensity,
) {
    let voice = (
        Name::new("Loop sound"),
        sound,
        QuietFor::default(),
        Transform::default(),
        ChildOf(source),
    );
    let mix = sound.mix();
    match sound {
        // Its own nodes rather than a pool's: the thruster makes its noise itself, and a
        // pool's node would keep the thrust it last had after its voice was given back.
        LoopSound::Engine => {
            let engine = commands
                .spawn((
                    voice,
                    ThrusterNode {
                        thrust: intensity.level,
                    },
                ))
                .id();
            // Both ears as the thruster makes them, rather than mixed to mono, for its swirl.
            let panner = SpatialBasicNode {
                downmix: false,
                ..mix.spatial(1.0)
            };
            let spatial = commands
                .spawn((
                    Name::new("Engine panner"),
                    panner,
                    Transform::default(),
                    ChildOf(engine),
                ))
                .id();
            commands.entity(engine).connect(spatial);
        }
        LoopSound::Sampled(sampled) => {
            commands.spawn((
                voice,
                LoopPool,
                SamplePlayer::new(samples.looped(sampled)).looping(),
                PlaybackSettings::default().with_speed(intensity.speed),
                sample_effects![mix.spatial(intensity.level)],
            ));
        }
    }
}

/// Sets each loop's thrust, or volume and pitch, from its source's state.
fn drive_loops(
    loops: Query<(Entity, &LoopSound, &ChildOf)>,
    sources: Query<LoopSource>,
    mut thrusters: Query<&mut ThrusterNode>,
    mut samplers: Query<(&SampleEffects, &mut PlaybackSettings)>,
    mut spatial: Query<&mut SpatialBasicNode>,
) {
    for (voice, &sound, child_of) in &loops {
        let Some(intensity) = sources
            .get(child_of.parent())
            .ok()
            .and_then(|source| source.intensity(sound))
        else {
            continue;
        };
        match sound {
            LoopSound::Engine => {
                let Ok(mut thruster) = thrusters.get_mut(voice) else {
                    continue;
                };
                if thruster.thrust != intensity.level {
                    thruster.thrust = intensity.level;
                }
            }
            LoopSound::Sampled(_) => {
                let Ok((effects, mut playback)) = samplers.get_mut(voice) else {
                    continue;
                };
                let Ok(mut node) = spatial.get_effect_mut(effects) else {
                    continue;
                };
                let volume = Volume::Linear(sound.mix().volume * intensity.level);
                if node.volume != volume {
                    node.volume = volume;
                }
                if (playback.speed - intensity.speed).abs() > 0.01 {
                    playback.speed = intensity.speed;
                }
            }
        }
    }
}

/// What playing a one-shot takes.
#[derive(SystemParam)]
struct OneShots<'w, 's> {
    commands: Commands<'w, 's>,
    files: Res<'w, SoundFiles>,
    output: Res<'w, AudioOutput>,
    ears: Query<'w, 's, &'static Transform, With<Ears>>,
}

impl OneShots<'_, '_> {
    fn has_output(&self) -> bool {
        self.output.is_playing()
    }

    /// Plays a variation of `file` at `at`, picked by `playing.seed`, so a burst doesn't
    /// repeat one recording. Silent without an audio output, and out of earshot, where it would
    /// only take a voice from a sound that is heard.
    fn play(&mut self, file: SoundFile, at: Vec2, playing: Playing) {
        if !in_earshot(&self.ears, at, file.mix().hearing_range) {
            return;
        }
        self.spawn(file, playing, Transform::from_translation(at.extend(0.0)));
    }

    /// Like [`Self::play`], where `source` is, and only as long as it is there. Also out of
    /// earshot: it is for long sounds, which a ship may come near enough to hear.
    fn play_on(&mut self, source: Entity, file: SoundFile, playing: Playing) {
        if let Some(sound) = self.spawn(file, playing, Transform::default()) {
            self.commands.entity(sound).insert(ChildOf(source));
        }
    }

    fn spawn(&mut self, file: SoundFile, playing: Playing, transform: Transform) -> Option<Entity> {
        if !self.has_output() {
            return None;
        }
        let variations = &self.files.0[file as usize];
        let sample = variations[(playing.seed % variations.len() as u64) as usize].clone();
        let mix = file.mix();
        let sound = self.commands.spawn((
            Name::new("One-shot sound"),
            OneShotPool,
            SamplePlayer::new(sample),
            PlaybackSettings::default().with_speed(playing.speed),
            sample_effects![mix.spatial(playing.level)],
            transform,
        ));
        Some(sound.id())
    }

    /// An explosion; `speed` below 1 makes it bigger.
    fn play_explosion(&mut self, at: Vec2, seed: u64, speed: f64) {
        self.play(
            SoundFile::Explosion,
            at,
            Playing::new(seed).speed(speed + wobble(seed)),
        );
    }

    /// A ship going dead: its hull cracks, its power arcs out, deep and long, and gas hisses
    /// out of it. No boom, so it doesn't pass for an explosion.
    fn play_breakdown(&mut self, at: Vec2, seed: u64) {
        let wobble = wobble(seed);
        for (file, level, speed) in [
            (SoundFile::ShipBreakdown, 1.0, 0.45),
            (SoundFile::ShieldBreak, 1.0, 0.4),
            (SoundFile::DockingGas, 1.6, 0.6),
        ] {
            let playing = Playing::new(seed).level(level).speed(speed + wobble);
            self.play(file, at, playing);
        }
    }
}

/// Something in a dead ship bursts: a small, dull bang.
fn play_breakdown_bursts(mut bursts: MessageReader<BreakdownBurst>, mut sounds: OneShots) {
    for burst in bursts.read() {
        let seed = burst.seed as u64;
        sounds.play(
            SoundFile::Explosion,
            burst.position,
            Playing::new(seed).level(0.25).speed(1.9 + wobble(seed)),
        );
        sounds.play(
            SoundFile::ShipBreakdown,
            burst.position,
            Playing::new(seed).level(0.4).speed(0.8 + wobble(seed)),
        );
    }
}

/// A little speed change from a seed, `0..=0.09`, so repeats don't sound mechanical.
fn wobble(seed: u64) -> f64 {
    (seed / 5 % 7) as f64 * 0.015
}

fn play_shot(
    fired: On<ShotFired>,
    projectiles: Query<(&Projectile, &Position)>,
    mut sounds: OneShots,
) {
    let Ok((projectile, position)) = projectiles.get(fired.entity) else {
        return;
    };
    let seed = fired.entity.to_bits();
    let (file, playing) = match projectile.kind {
        ProjectileKind::Bolt => (
            SoundFile::Shot,
            Playing::new(seed).speed(0.95 + wobble(seed)),
        ),
        // Louder and deeper the more it charged.
        ProjectileKind::Charged { charge } => {
            let playing = Playing::new(seed)
                .level(0.4 + 0.6 * charge)
                .speed(1.15 - 0.3 * charge as f64 + wobble(seed));
            (SoundFile::ChargedShot, playing)
        }
        ProjectileKind::Ion => (
            SoundFile::IonShot,
            Playing::new(seed).speed(0.95 + wobble(seed)),
        ),
        ProjectileKind::Shell => (
            SoundFile::LauncherShot,
            Playing::new(seed).speed(0.55 + wobble(seed)),
        ),
        // The launcher's thump, deeper and louder.
        ProjectileKind::Rocket | ProjectileKind::EmpRocket => (
            SoundFile::LauncherShot,
            Playing::new(seed).level(1.0).speed(0.4 + wobble(seed)),
        ),
    };
    sounds.play(file, position.0, playing);
}

/// How long (ticks) after a ship's end its sound still plays: time for the news to arrive.
const SHIP_END_NEWS_TICKS: u64 = TICK_HZ as u64;

/// Only if the ship was just destroyed: a client that comes near where one died long ago is
/// sent it then, `ShipInactive` and all.
fn play_ship_end(
    add: On<Add<ShipInactive>>,
    tick: Res<SimTick>,
    ships: Query<&ShipInactive>,
    mut sounds: OneShots,
) {
    let Ok(&inactive) = ships.get(add.entity) else {
        return;
    };
    match inactive {
        ShipInactive::Destroyed { at_tick, .. }
            if tick.0.abs_diff(at_tick) > SHIP_END_NEWS_TICKS => {}
        // Deeper than a mine or seeker going off.
        ShipInactive::Destroyed {
            at,
            end: ShipEnd::Explosion,
            ..
        } => sounds.play_explosion(at, add.entity.to_bits(), 0.8),
        ShipInactive::Destroyed {
            at,
            end: ShipEnd::Derelict,
            ..
        } => sounds.play_breakdown(at, add.entity.to_bits()),
        ShipInactive::Aboard | ShipInactive::Extracted { .. } => {}
    }
}

fn play_sim_explosions(
    explosions: Query<(Entity, &Explosion, &Position), Added<Explosion>>,
    mut sounds: OneShots,
) {
    for (entity, explosion, position) in &explosions {
        let seed = entity.to_bits();
        match explosion.burst {
            Burst::Blast(_) => sounds.play_explosion(position.0, seed, 1.0),
            // The electric arc of a breaking shield, much deeper and louder.
            Burst::Emp(_) => sounds.play(
                SoundFile::ShieldBreak,
                position.0,
                Playing::new(seed).level(2.2).speed(0.5 + wobble(seed)),
            ),
        }
    }
}

/// Something built breaking up: the clang of its hull, lower the bigger it is, and the crackle
/// of its electronics going out if it had any. A transport explodes on top. Heard whether or not the spot is in sight.
fn play_breakups(
    breakups: Query<(Entity, &Breakup, &Position), Added<Breakup>>,
    mut sounds: OneShots,
) {
    for (entity, breakup, position) in &breakups {
        let seed = entity.to_bits();
        let (level, speed, crackle_speed) = match breakup.of {
            Breakable::Grappler | Breakable::Scavenger | Breakable::Collector => {
                (0.8, 0.8, Some(1.5))
            }
            Breakable::GuardScout | Breakable::GuardProbe => (0.8, 0.75, Some(1.3)),
            Breakable::Probe | Breakable::Decoy => (0.5, 1.2, Some(2.0)),
            Breakable::Rig(RigKind::Mining) | Breakable::CanisterDepot => (0.9, 0.65, Some(1.3)),
            Breakable::Rig(RigKind::Compressing) => (1.0, 0.55, Some(1.2)),
            Breakable::Synthesizer => (1.0, 0.45, Some(1.0)),
            Breakable::Sentry => (0.85, 0.7, Some(1.4)),
            Breakable::Canister => (0.8, 0.7, None),
            Breakable::ShipPart => (1.0, 0.75, Some(1.1)),
            Breakable::Nest => (1.0, 0.5, None),
            Breakable::DerelictShip => (0.9, 0.55, None),
            Breakable::Transport => {
                // Deeper than a ship's.
                sounds.play_explosion(position.0, seed, 0.55);
                (1.0, 0.4, Some(0.8))
            }
        };
        sounds.play(
            SoundFile::Breakup,
            position.0,
            Playing::new(seed).level(level).speed(speed + wobble(seed)),
        );
        if let Some(crackle_speed) = crackle_speed {
            sounds.play(
                SoundFile::ShieldBreak,
                position.0,
                Playing::new(seed)
                    .level(0.35 * level)
                    .speed(crackle_speed + wobble(seed)),
            );
        }
    }
}

fn play_rig_presses(mut pressed: MessageReader<RigPressed>, mut sounds: OneShots) {
    for press in pressed.read() {
        let seed = press.rig.to_bits();
        sounds.play(SoundFile::RigPress, press.at, Playing::new(seed));
    }
}

fn play_fused_substances(mut fused: MessageReader<SubstanceFused>, mut sounds: OneShots) {
    for substance in fused.read() {
        let seed = substance.synthesizer.to_bits();
        sounds.play(SoundFile::SubstanceFused, substance.at, Playing::new(seed));
    }
}

/// Area (m²) of a rock that crumbles at full level.
const LOUDEST_CRUMBLE_AREA: f32 = 3.0;

/// A small rock crumbling: the thud of rocks landing, lower the bigger it is.
fn play_crumbling_rocks(mut crumbled: MessageReader<CrumbledRock>, mut sounds: OneShots) {
    for rock in crumbled.read() {
        let size = (rock.area / LOUDEST_CRUMBLE_AREA).sqrt().clamp(0.3, 1.0);
        let seed = rock.position.x.to_bits() as u64 ^ (rock.position.y.to_bits() as u64) << 16;
        sounds.play(
            SoundFile::RockBump,
            rock.position,
            Playing::new(seed)
                .level(size)
                .speed(1.2 - 0.4 * size as f64 + wobble(seed)),
        );
    }
}

/// A cannon's bolt landing, where it hit: a crackling zap on a shield, a clang with a thump
/// behind it on a hull, stone cracking on rock; louder and deeper the more the shot was
/// charged. Shells and rockets are heard by their blast.
fn play_landed_shots(mut landed: MessageReader<ShotLanded>, mut sounds: OneShots) {
    for shot in landed.read() {
        let charge = match shot.kind {
            ProjectileKind::Bolt | ProjectileKind::Ion => 0.0,
            ProjectileKind::Charged { charge } => charge,
            ProjectileKind::Shell | ProjectileKind::Rocket | ProjectileKind::EmpRocket => continue,
        };
        let file = match shot.surface {
            HitSurface::Shield => SoundFile::ShieldImpact,
            HitSurface::Hull => SoundFile::HullImpact,
            HitSurface::Rock => SoundFile::RockImpact,
        };
        // Bolts of a burst land with similar seeds: spread them over the variations.
        let seed = (u64::from(shot.seed).wrapping_mul(0x9E37_79B9_7F4A_7C15)) >> 32;
        sounds.play(
            file,
            shot.at,
            Playing::new(seed)
                .level(0.8 + 0.6 * charge)
                .speed(0.95 - 0.25 * f64::from(charge) + wobble(seed)),
        );
    }
}

/// How much louder a transport's shield breaks than a ship's.
const TRANSPORT_SHIELD_BREAK_LEVEL: f32 = 2.0;

fn play_shield_impacts(
    mut impacts: MessageReader<ShieldImpact>,
    shielded: Query<(&Position, Has<Transport>)>,
    mut sounds: OneShots,
) {
    for &impact in impacts.read() {
        let (ShieldImpact::Knock { entity } | ShieldImpact::Break { entity }) = impact;
        let Ok((position, is_transport)) = shielded.get(entity) else {
            continue;
        };
        let (file, speed, level) = match impact {
            // A short electronic sweep; the break, an electric arc crackling out: a
            // transport's, deeper and louder.
            ShieldImpact::Knock { .. } => (SoundFile::ShieldHit, 1.0, 1.0),
            ShieldImpact::Break { .. } if is_transport => {
                (SoundFile::ShieldBreak, 0.7, TRANSPORT_SHIELD_BREAK_LEVEL)
            }
            ShieldImpact::Break { .. } => (SoundFile::ShieldBreak, 1.0, 1.0),
        };
        let seed = entity.to_bits() ^ (position.0.x.to_bits() as u64);
        sounds.play(
            file,
            position.0,
            Playing::new(seed).speed(speed + wobble(seed)).level(level),
        );
    }
}

/// A ram connecting: the metal impact, slowed down to a clang, over a rock's thud for the
/// weight behind it; deeper and louder the harder it hits.
fn play_ram_hits(mut hits: MessageReader<RamHit>, mut sounds: OneShots) {
    for hit in hits.read() {
        let seed = hit.rammer.to_bits() ^ hit.at.x.to_bits() as u64;
        let level = (0.6 + 0.4 * hit.strength).min(1.0);
        let deeper = 0.1 * (hit.strength as f64 - 1.0);
        sounds.play(
            SoundFile::RamHit,
            hit.at,
            Playing::new(seed)
                .level(level)
                .speed(0.6 - deeper + wobble(seed)),
        );
        sounds.play(
            SoundFile::RockBump,
            hit.at,
            Playing::new(seed.rotate_left(13))
                .level(level)
                .speed(0.55 - deeper + wobble(seed)),
        );
    }
}

/// When the client last heard a mine arm: its detonation tick, so a rollback replaying
/// the same arming plays nothing new.
#[derive(Component)]
struct HeardArming(Option<u64>);

/// A mine beeps as it notices a ship and arms.
fn play_mine_arming(
    mut mines: Query<(Entity, &Mine, &Position, Option<&mut HeardArming>), Changed<Mine>>,
    mut sounds: OneShots,
) {
    for (entity, &mine, position, heard) in &mut mines {
        let armed = match mine {
            Mine::Settling { .. } | Mine::Idle => None,
            Mine::Armed { detonate_tick } => Some(detonate_tick),
        };
        let Some(mut heard) = heard else {
            sounds.commands.entity(entity).insert(HeardArming(armed));
            continue;
        };
        if armed.is_some() && heard.0 != armed {
            sounds.play(
                SoundFile::MineArmed,
                position.0,
                Playing::new(entity.to_bits()),
            );
        }
        heard.0 = armed;
    }
}

/// The role the client last heard a GuardShip in, so a flanker signals once as it breaks
/// off.
#[derive(Component)]
struct HeardRole(GuardRole);

/// A GuardShip breaking off to flank signals it: the mine's beep, lower, until the Guards
/// have sounds of their own.
fn play_guard_flankers(
    mut guards: Query<(Entity, &GuardShip, &Position, Option<&mut HeardRole>), Changed<GuardShip>>,
    mut sounds: OneShots,
) {
    for (entity, guard, position, heard) in &mut guards {
        let Some(mut heard) = heard else {
            sounds.commands.entity(entity).insert(HeardRole(guard.role));
            continue;
        };
        if guard.role == GuardRole::Flanker && heard.0 != GuardRole::Flanker {
            let seed = entity.to_bits();
            sounds.play(
                SoundFile::MineArmed,
                position.0,
                Playing::new(seed).speed(0.62 + wobble(seed)),
            );
        }
        heard.0 = guard.role;
    }
}

/// Space gathering for a warp, heard until something goes through the rift or it has closed again.
/// The sound ends as the warp comes, so it runs faster for one that comes sooner (a transport
/// leaving) and slower, and so deeper, for one that is told earlier (a ship's).
fn play_gathering_space(mut gathers: MessageReader<RiftOpens>, mut sounds: OneShots) {
    for gather in gathers.read() {
        let speed = OPENING_SECS / gather.secs_left.max(1.0);
        sounds.play_on(
            gather.rift,
            SoundFile::SpaceGathering,
            Playing::new(0).speed(speed as f64),
        );
    }
}

/// Space tearing open: deep for a transport, higher for a ship, higher still and quieter for
/// each Guard.
fn play_torn_space(mut torn: MessageReader<RiftPassed>, mut sounds: OneShots) {
    for (index, tear) in torn.read().enumerate() {
        let seed = index as u64 * 5;
        let (level, speed) = match tear.traveller {
            WarpTraveller::ArrivingTransport => (1.0, 0.85),
            WarpTraveller::LeavingTransport => (1.0, 0.95),
            WarpTraveller::LeavingShip => (0.8, 1.15),
            WarpTraveller::Guard => (0.4, 1.5),
        };
        sounds.play(
            SoundFile::SpaceTearing,
            tear.at,
            Playing::new(seed).level(level).speed(speed + wobble(seed)),
        );
    }
}

/// Each step of docking at the transport's rear: arms and gas as they unfold, arms as they
/// reach, a clang as the claws grip and a deeper one as the ship sits in its berth.
fn play_docking_steps(
    mut stepped: MessageReader<DockingStepped>,
    config: Res<TransportConfig>,
    transports: Query<&Transform, With<Transport>>,
    mut sounds: OneShots,
) {
    for step in stepped.read() {
        let Ok(transform) = transports.get(step.transport) else {
            continue;
        };
        let rear = Vec3::NEG_Y * config.half_size.y;
        let at = transform.transform_point(rear).truncate();
        let seed = step.transport.to_bits();
        let mut play = |file, speed| sounds.play(file, at, Playing::new(seed).speed(speed));
        match step.to {
            DockingStep::ReelingIn => {
                play(SoundFile::DockingArms, 0.8);
                play(SoundFile::DockingGas, 1.2);
            }
            DockingStep::Gripping => play(SoundFile::DockingArms, 1.0),
            DockingStep::Gripped => {
                play(SoundFile::DockingClamps, 0.6);
                play(SoundFile::DockingGas, 1.0);
                play(SoundFile::DockingArms, 0.6);
            }
            DockingStep::Seated => {
                play(SoundFile::DockingClamps, 0.4);
                play(SoundFile::DockingGas, 0.75);
            }
            DockingStep::Apart => match step.from {
                DockingStep::ReelingIn | DockingStep::Gripping => {
                    play(SoundFile::DockingArms, 1.1);
                    play(SoundFile::DockingGas, 1.2);
                }
                DockingStep::Apart | DockingStep::Gripped | DockingStep::Seated => {}
            },
        }
    }
}

/// A GuardProbe that found the player's ship: the scavenger's chirp, deep, at the probe,
/// until the Guards have sounds of their own.
fn play_guard_probe_finds(
    mut found: MessageReader<crate::guards::GuardProbeFoundShip>,
    mut sounds: OneShots,
) {
    for find in found.read() {
        let seed = find.ship.to_bits();
        sounds.play(
            SoundFile::ScavengerSpots,
            find.probe_position,
            Playing::new(seed).speed(0.55 + wobble(seed)),
        );
    }
}

/// The pulse of a scout's signal the client last beeped: the tick its signal is done, and
/// how many pulses were left, so a rollback replaying the same pulse plays nothing new.
#[derive(Component)]
struct HeardPulse(Option<(u64, u64)>);

/// A signalling scout beeps with every pulse, higher as the signal nears its end: the
/// mine's beep, quick and high, until the Guards have sounds of their own.
fn play_scout_signals(
    tick: Res<SimTick>,
    config: Res<GuardConfig>,
    mut scouts: Query<(Entity, &GuardScout, &Position, Option<&mut HeardPulse>)>,
    mut sounds: OneShots,
) {
    for (entity, scout, position, heard) in &mut scouts {
        let pulse = match *scout {
            GuardScout::Signalling { done_tick, .. } => {
                let left = done_tick.saturating_sub(tick.0);
                Some((done_tick, left.div_ceil(crate::guards::SIGNAL_PULSE_TICKS)))
            }
            GuardScout::Roaming { .. }
            | GuardScout::Investigating { .. }
            | GuardScout::Shadowing { .. } => None,
        };
        let Some(mut heard) = heard else {
            sounds.commands.entity(entity).insert(HeardPulse(pulse));
            continue;
        };
        if let Some((done_tick, _)) = pulse
            && heard.0 != pulse
        {
            let left = done_tick.saturating_sub(tick.0) as f64;
            let done = 1.0 - left / config.scout.signal_ticks.max(1) as f64;
            let seed = entity.to_bits();
            sounds.play(
                SoundFile::MineArmed,
                position.0,
                Playing::new(seed).speed(1.25 + 0.5 * done + wobble(seed)),
            );
        }
        heard.0 = pulse;
    }
}

/// Whether the client last heard a tug fetching, so it chirps once as it sets off.
#[derive(Component)]
struct HeardFetching(bool);

/// A tug chirps as it spots loot and sets off for it: a collector higher than a
/// scavenger, and quieter, as it does so for as long as its rigs drill.
fn play_tug_spotting(
    mut tugs: Query<(Entity, &Tug, &Position, Option<&mut HeardFetching>), Changed<Tug>>,
    mut sounds: OneShots,
) {
    for (entity, tug, position, heard) in &mut tugs {
        let fetching = match tug.task {
            TugTask::Fetching { .. } => true,
            TugTask::Waiting | TugTask::Towing { .. } => false,
        };
        let Some(mut heard) = heard else {
            sounds
                .commands
                .entity(entity)
                .insert(HeardFetching(fetching));
            continue;
        };
        if fetching && !heard.0 {
            let seed = entity.to_bits();
            let (level, speed) = match tug.kind {
                TugKind::Scavenger => (1.0, 0.97),
                TugKind::MachineCollector { .. } | TugKind::ShipCollector { .. } => (0.6, 1.35),
            };
            sounds.play(
                SoundFile::ScavengerSpots,
                position.0,
                Playing::new(seed).level(level).speed(speed + wobble(seed)),
            );
        }
        heard.0 = fetching;
    }
}

/// Whether the client last saw a canister moored, so the clamps sound once as they close.
#[derive(Component)]
struct HeardMoored(bool);

/// The clamps of a depot's berth closing on a canister.
fn play_moorings(
    mut canisters: Query<
        (Entity, &Canister, &Position, Option<&mut HeardMoored>),
        Changed<Canister>,
    >,
    mut sounds: OneShots,
) {
    for (entity, canister, position, heard) in &mut canisters {
        let moored = matches!(canister.custody, Custody::Moored { .. });
        let Some(mut heard) = heard else {
            sounds.commands.entity(entity).insert(HeardMoored(moored));
            continue;
        };
        if moored && !heard.0 {
            let seed = entity.to_bits();
            sounds.play(
                SoundFile::DockingClamps,
                position.0,
                Playing::new(seed).level(0.6).speed(1.1 + wobble(seed)),
            );
        }
        heard.0 = moored;
    }
}

/// A chirp at the player's ship when one of its probes finds a ship: the scavenger's,
/// higher, until the probe has a sound of its own.
fn play_track_chirps(
    mut started: MessageReader<crate::tracking::TrackStarted>,
    mut sounds: OneShots,
) {
    for track in started.read() {
        sounds.play(
            SoundFile::ScavengerSpots,
            track.observer_position,
            Playing::new(0).speed(1.35),
        );
    }
}

/// Two rising blips once a local ship's scan is done; falling ones, twice, once it was scanned.
fn play_scan_news(mut news: MessageReader<ScanNews>, mut sounds: OneShots) {
    for &news in news.read() {
        let (file, at) = match news {
            ScanNews::Finished { at } => (SoundFile::ScanFinished, at),
            ScanNews::Scanned { at } => (SoundFile::CargoScanned, at),
        };
        sounds.play(file, at, Playing::new(0));
    }
}

fn play_slowed_engines(mut slowed: MessageReader<EnginesSlowed>, mut sounds: OneShots) {
    for slowed in slowed.read() {
        let seed = slowed.ship.to_bits();
        let playing = Playing::new(seed).speed(0.95 + wobble(seed));
        sounds.play(SoundFile::EnginesSlowed, slowed.at, playing);
    }
}

/// A prospector found Brack for a local player: a quiet chirp, higher than a track's.
/// Better ones are discoveries ([`play_discoveries`]).
fn play_common_finds(mut found: MessageReader<ProspectorFound>, mut sounds: OneShots) {
    for find in found.read() {
        if Thing::Substance(find.kind).rarity() == Rarity::Common {
            sounds.play(
                SoundFile::ScavengerSpots,
                find.ship_position,
                Playing::new(0).speed(1.7).level(0.6),
            );
        }
    }
}

/// A prospector chirps softly as it starts on a rock, for all in earshot.
fn play_prospector_scans(
    probes: Query<(Entity, &Probe, &Transform), Changed<Probe>>,
    mut scanned: Local<EntityHashMap<Entity>>,
    mut gone: RemovedComponents<Probe>,
    mut sounds: OneShots,
) {
    for drone in gone.read() {
        scanned.remove(&drone);
    }
    for (drone, probe, transform) in &probes {
        if let ProbeKind::Prospector {
            task: ProspectorTask::Scanning { rock, .. },
        } = probe.kind
            && scanned.insert(drone, rock) != Some(rock)
        {
            sounds.play(
                SoundFile::ScavengerSpots,
                transform.translation.truncate(),
                Playing::new(0).speed(2.2).level(0.35),
            );
        }
    }
}

/// The health the client last heard of something, to tell a hit from a rollback that
/// replays to the same health.
#[derive(Component)]
struct HeardHealth(f32);

/// Damage that loses this much health or more plays at full level.
const LOUDEST_HIT: f32 = 30.0;

/// A rock chipped by a knock or a blast, or a hull (a ship's, a sentry's, a transport's or
/// one of its containers) taking damage, also only a part of it: from the replicated
/// health, like the shield's sounds. Not by a bolt, which [`play_landed_shots`] plays.
fn play_health_hits(
    mut hit: Query<
        (
            Entity,
            (&Health, Option<&ConfirmedHistory<Health>>),
            Option<(&HitZones, Option<&ConfirmedHistory<HitZones>>)>,
            Option<(&PartConditions, Option<&ConfirmedHistory<PartConditions>>)>,
            &Position,
            Option<&mut HeardHealth>,
            Has<Asteroid>,
        ),
        Or<(
            Changed<Health>,
            Changed<HitZones>,
            Changed<PartConditions>,
            Changed<ConfirmedHistory<Health>>,
            Changed<ConfirmedHistory<HitZones>>,
            Changed<ConfirmedHistory<PartConditions>>,
        )>,
    >,
    time: Res<Time>,
    mut bolts: ResMut<UnseenBoltDamage>,
    mut sounds: OneShots,
) {
    for (entity, health, zones, parts, position, heard, is_rock) in &mut hit {
        let Some(health) = confirmed_state(health.0, health.1) else {
            continue;
        };
        let zones = zones.and_then(|(zones, confirmed)| confirmed_state(zones, confirmed));
        let parts = parts.and_then(|(parts, confirmed)| confirmed_state(parts, confirmed));
        let current = health.current
            + zones.map_or(0.0, |zones| {
                zones.0.iter().map(|zone| zone.health.current).sum()
            })
            + parts.map_or(0.0, |parts| parts.iter().map(|part| part.current).sum());
        let Some(mut heard) = heard else {
            sounds.commands.entity(entity).insert(HeardHealth(current));
            continue;
        };
        let lost = heard.0 - current;
        heard.0 = current;
        if lost <= 0.0 || bolts.explains_loss(entity, DamageLayer::Body, time.elapsed_secs()) {
            continue;
        }
        let file = if is_rock {
            SoundFile::RockHit
        } else {
            SoundFile::HullHit
        };
        let seed = entity.to_bits() ^ current.to_bits() as u64;
        let level = (lost / LOUDEST_HIT).clamp(0.35, 1.0);
        sounds.play(
            file,
            position.0,
            Playing::new(seed).level(level).speed(0.92 + wobble(seed)),
        );
    }
}

/// The containers of a transport the client last heard shot open.
#[derive(Component)]
struct HeardBreaches([bool; CONTAINERS]);

impl HeardBreaches {
    fn of(transport: &Transport) -> Self {
        Self(
            transport
                .containers
                .map(|container| matches!(container, Container::Breached)),
        )
    }
}

/// A container shot open: a small, sharp explosion and the clang of its roof tearing.
fn play_container_breaches(
    mut transports: Query<
        (Entity, &Transport, &Position, Option<&mut HeardBreaches>),
        Changed<Transport>,
    >,
    mut sounds: OneShots,
) {
    for (entity, transport, position, heard) in &mut transports {
        let now = HeardBreaches::of(transport);
        let Some(mut heard) = heard else {
            sounds.commands.entity(entity).insert(now);
            continue;
        };
        for index in (0..CONTAINERS).filter(|&index| now.0[index] && !heard.0[index]) {
            let seed = entity.to_bits() ^ index as u64;
            // Higher than a mine: a smaller blast.
            sounds.play_explosion(position.0, seed, 1.35);
            sounds.play(
                SoundFile::HullHit,
                position.0,
                Playing::new(seed).speed(0.7 + wobble(seed)),
            );
        }
        *heard = now;
    }
}

/// Closing speed (m/s) below which an asteroid touching something makes no sound, and at
/// which it is loudest.
const QUIETEST_BUMP: f32 = 1.5;
const LOUDEST_BUMP: f32 = 12.0;
/// Mass (kg) of the lighter body from which a bump sounds in full: a pebble only ticks.
const HEAVY_BUMP_MASS: f32 = 50_000.0;
/// Bumps quieter than this (of the mix) aren't played, so chips rattling about don't take
/// voices for sounds no one hears.
const QUIETEST_BUMP_LEVEL: f32 = 0.05;

/// Asteroids knocking into each other or into anything else, as loud as they close fast
/// and as the lighter body is heavy, and deeper for heavier bodies. Pickups make no sound.
///
/// Contacts are read the way the sim's impact damage reads them (`kyper_sim::impact`):
/// those the solver pushed apart this step, closing at the velocities before it. Resting
/// contacts close at about nothing, so they stay quiet. (Avian's own "started touching"
/// flag is cleared before the step ends.)
fn play_rock_bumps(
    collisions: Collisions,
    bodies: Query<
        (
            &PreStepVelocity,
            &avian2d::prelude::ComputedMass,
            Has<Asteroid>,
        ),
        Without<Pickup>,
    >,
    mut sounds: OneShots,
) {
    if !sounds.has_output() {
        return;
    }
    for pair in collisions.iter() {
        let (Some(entity1), Some(entity2)) = (pair.body1, pair.body2) else {
            continue;
        };
        let Ok([(velocity1, mass1, rock1), (velocity2, mass2, rock2)]) =
            bodies.get_many([entity1, entity2])
        else {
            continue;
        };
        if !rock1 && !rock2 {
            continue;
        }
        let velocity_at = |velocity: &PreStepVelocity, offset: Vec2| {
            velocity.linear + velocity.angular * offset.perp()
        };
        let hardest = pair
            .manifolds
            .iter()
            .flat_map(|manifold| {
                manifold
                    .points
                    .iter()
                    .map(move |point| (manifold.normal, point))
            })
            .filter(|(_, point)| point.normal_impulse > 0.0)
            .map(|(normal, point)| {
                let closing = (velocity_at(velocity1, point.anchor1)
                    - velocity_at(velocity2, point.anchor2))
                .dot(normal);
                (closing, point.point)
            })
            .max_by(|a, b| a.0.total_cmp(&b.0));
        let Some((closing_speed, at)) = hardest else {
            continue;
        };
        if closing_speed < QUIETEST_BUMP {
            continue;
        }
        let lighter = mass1.value().min(mass2.value());
        let weight = (lighter / HEAVY_BUMP_MASS).sqrt().clamp(0.2, 1.0);
        let force =
            ((closing_speed - QUIETEST_BUMP) / (LOUDEST_BUMP - QUIETEST_BUMP)).clamp(0.15, 1.0);
        if force * weight < QUIETEST_BUMP_LEVEL {
            continue;
        }
        let seed = entity1.to_bits() ^ entity2.to_bits().rotate_left(17);
        let playing = Playing::new(seed)
            .level(force * weight)
            .speed(1.3 - 0.4 * weight as f64 + wobble(seed));
        sounds.play(SoundFile::RockBump, at, playing);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    /// An app that starts and stops loops, with one pair of ears at the origin.
    fn app() -> App {
        let mut app = App::new();
        app.init_resource::<Time>()
            .insert_resource(AudioOutput::Playing)
            .add_systems(Update, start_and_stop_loops);
        app.insert_resource(SoundSamples {
            loops: vec![Handle::default(); SampledLoop::ALL.len()],
        });
        let ship = app.world_mut().spawn_empty().id();
        app.world_mut().spawn((Ears { ship }, Transform::default()));
        app
    }

    fn voices(app: &mut App) -> Vec<LoopSound> {
        let world = app.world_mut();
        world.query::<&LoopSound>().iter(world).copied().collect()
    }

    fn advance(app: &mut App, seconds: f32) {
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_secs_f32(seconds));
        app.update();
    }

    const BEAM: LoopSound = LoopSound::Sampled(SampledLoop::TractorBeam);

    #[test]
    fn idle_and_far_away_sources_hold_no_voice() {
        let mut app = app();
        let searching = TractorBeam::Searching { direction: Vec2::X };
        app.world_mut().spawn((
            Position::default(),
            Propulsion::default(),
            TractorBeam::Idle,
        ));
        app.world_mut()
            .spawn((Position::from_xy(50.0, 0.0), searching));
        app.world_mut().spawn((
            Position::from_xy(10.0, 0.0),
            searching,
            ShipInactive::Aboard,
        ));
        advance(&mut app, 0.1);
        assert_eq!(voices(&mut app), []);

        app.world_mut()
            .spawn((Position::from_xy(10.0, 0.0), searching));
        advance(&mut app, 0.1);
        assert_eq!(voices(&mut app), [BEAM]);
    }

    /// A client that comes near where a ship died long ago is only sent it then.
    #[test]
    fn a_ship_end_is_heard_only_while_it_is_news() {
        for (end, sounds) in [(ShipEnd::Explosion, 1), (ShipEnd::Derelict, 3)] {
            for (age, heard) in [
                (0, sounds),
                (SHIP_END_NEWS_TICKS, sounds),
                (SHIP_END_NEWS_TICKS + 1, 0),
            ] {
                let mut app = app();
                app.insert_resource(SimTick(1000))
                    .insert_resource(SoundFiles(
                        SoundFile::ALL.map(|_| vec![Handle::default()]).into(),
                    ))
                    .add_observer(play_ship_end);
                app.world_mut().spawn(ShipInactive::Destroyed {
                    at: Vec2::ZERO,
                    at_tick: 1000 - age,
                    end,
                });
                app.world_mut().flush();
                let world = app.world_mut();
                let played = world.query::<&OneShotPool>().iter(world).count();
                assert_eq!(played, heard, "{end:?}, {age} ticks ago");
            }
        }
    }

    #[test]
    fn a_loop_gives_its_voice_back_once_quiet() {
        let mut app = app();
        let beam = app
            .world_mut()
            .spawn((
                Position::default(),
                TractorBeam::Searching { direction: Vec2::X },
            ))
            .id();
        advance(&mut app, 0.1);
        assert_eq!(voices(&mut app), [BEAM]);

        *app.world_mut().get_mut::<TractorBeam>(beam).unwrap() = TractorBeam::Idle;
        advance(&mut app, 0.5 * LOOP_HOLD);
        assert_eq!(voices(&mut app), [BEAM], "held through a short pause");
        advance(&mut app, 0.6 * LOOP_HOLD);
        assert_eq!(voices(&mut app), []);
    }

    #[test]
    fn a_thrusting_ship_plays_its_own_engine_but_a_settling_spin_is_silent() {
        let mut app = app();
        // A spin the turn controller is still settling: turning at 5%, worth 2.5% of thrust.
        let settling = Propulsion {
            linear: Vec2::ZERO,
            angular: 0.05,
        };
        app.world_mut().spawn((Position::default(), settling));
        advance(&mut app, 0.1);
        assert_eq!(voices(&mut app), []);

        let thrusting = Propulsion {
            linear: Vec2::new(0.0, 0.8),
            angular: 0.0,
        };
        app.world_mut()
            .spawn((Position::from_xy(5.0, 0.0), thrusting));
        advance(&mut app, 0.1);
        assert_eq!(voices(&mut app), [LoopSound::Engine]);
        let world = app.world_mut();
        let (engine, thruster) = world
            .query::<(Entity, &ThrusterNode)>()
            .single(world)
            .unwrap();
        assert!(
            thruster.thrust > 0.7 && thruster.thrust < 0.8,
            "{}",
            thruster.thrust
        );
        let panner = world
            .query::<(&SpatialBasicNode, &ChildOf)>()
            .single(world)
            .unwrap();
        assert_eq!(
            panner.1.parent(),
            engine,
            "the engine pans through a node of its own"
        );
    }

    #[test]
    fn a_one_shot_out_of_earshot_takes_no_voice() {
        let mut app = app();
        let hearing_range = SoundFile::Shot.mix().hearing_range;
        app.insert_resource(SoundFiles(vec![
            vec![Handle::default()];
            SoundFile::ALL.len()
        ]))
        .add_systems(Update, move |mut sounds: OneShots| {
            for distance in [hearing_range - 1.0, hearing_range + 1.0] {
                sounds.play(SoundFile::Shot, Vec2::X * distance, Playing::new(0));
            }
        });
        app.update();
        let world = app.world_mut();
        let mut voices = world.query_filtered::<&Transform, With<OneShotPool>>();
        let distances: Vec<f32> = voices.iter(world).map(|at| at.translation.x).collect();
        assert_eq!(distances, [hearing_range - 1.0]);
    }

    /// The audio graph without anything that plays it, as on a machine without an audio output.
    /// Bevy's own error handler makes any error of it a panic.
    #[test]
    fn sounds_start_only_while_there_is_an_output() {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            AssetPlugin::default(),
            TransformPlugin,
            bevy_seedling::SeedlingCorePlugin,
            output::plugin,
        ))
        .register_node::<ThrusterNode>()
        .add_systems(Startup, (spawn_pools, load_sound_files))
        .add_systems(
            Update,
            (
                synthesize_samples
                    .run_if(has_output)
                    .run_if(not(resource_exists::<SoundSamples>)),
                start_and_stop_loops,
                |mut sounds: OneShots| sounds.play(SoundFile::Shot, Vec2::ZERO, Playing::new(0)),
            )
                .chain(),
        );
        app.finish();
        app.cleanup();
        let ship = app.world_mut().spawn_empty().id();
        app.world_mut().spawn((Ears { ship }, Transform::default()));
        app.world_mut().spawn((
            Position::default(),
            Propulsion {
                linear: Vec2::Y,
                angular: 0.0,
            },
            TractorBeam::Searching { direction: Vec2::X },
        ));
        let one_shots = |app: &mut App| {
            let world = app.world_mut();
            let mut players = world.query_filtered::<(), (With<OneShotPool>, With<SamplePlayer>)>();
            players.iter(world).count()
        };
        for _ in 0..3 {
            app.update();
        }
        assert_eq!(voices(&mut app), []);
        assert_eq!(one_shots(&mut app), 0);

        // The first device comes.
        let rate = std::num::NonZeroU32::new(48_000).unwrap();
        app.insert_resource(SampleRate::new(rate));
        app.world_mut()
            .trigger(bevy_seedling::context::StreamRestartEvent {
                previous_rate: rate,
                current_rate: rate,
            });
        app.update();
        app.update();
        assert_eq!(voices(&mut app), [LoopSound::Engine, BEAM]);
        let is_heard = app
            .world_mut()
            .resource_mut::<AudioContext>()
            .with(|context| {
                let output = context.graph_out_node_id();
                context.edges().any(|edge| edge.dst_node == output)
            });
        assert!(is_heard, "the graph leads to the output");
        let played = one_shots(&mut app);
        assert!(played > 0);

        // It goes again.
        app.world_mut()
            .trigger(bevy_seedling::context::PreStreamRestartEvent);
        for _ in 0..3 {
            app.update();
        }
        assert_eq!(one_shots(&mut app), played);
    }
}
