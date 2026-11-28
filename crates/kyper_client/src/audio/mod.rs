//! Proximity sound (PLAN §7.5). Presentation only.
//!
//! Every sound plays where it happens and is heard from the nearest local ship (each
//! local ship carries a listener; `bevy_seedling` mixes each sound against the closest
//! one), panned by where it is on screen and fading out linearly to silence at its
//! hearing range. Sight doesn't matter: a ship hiding in a shadow can't be seen but can
//! be heard, so hiding means going quiet as well as dark.
//!
//! The sounds are synthesized at startup ([`synth`]), at the output's sample rate, except
//! the thrusters' roar, which is shaped live from noise ([`thruster`]).

mod synth;
mod thruster;

use std::num::NonZeroUsize;

use avian2d::prelude::Position;
use bevy::prelude::*;
use bevy_seedling::{
    context::SampleRate,
    firewheel::{
        dsp::distance_attenuation::{DistanceAttenuation, DistanceModel},
        sample_resource::InterleavedResourceF32,
    },
    prelude::*,
};
use kyper_sim::{prelude::*, seeker::Seeker};

use crate::{GameState, LocalShip, shield::ShieldImpact};
use thruster::ThrusterNode;

/// Sounds closer than this (m) play at full volume.
const FULL_VOLUME_DISTANCE: f32 = 4.0;

pub fn plugin(app: &mut App) {
    app.add_plugins(SeedlingPlugins)
        .register_node::<ThrusterNode>()
        .add_systems(Startup, spawn_pools)
        .add_systems(
            Update,
            synthesize_samples.run_if(resource_exists::<SampleRate>).run_if(not(resource_exists::<SoundSamples>)),
        )
        .add_systems(Update, (follow_ships, drive_engines, drive_loops, play_shield_impacts, play_sim_explosions))
        .add_observer(add_listener)
        .add_observer(add_engine_loop)
        .add_observer(add_beam_loop)
        .add_observer(add_seeker_loop)
        .add_observer(play_shot)
        .add_observer(play_ship_explosion);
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

/// A ship's thrusters: stereo noise through its [`ThrusterNode`].
const ENGINE_MIX: Mix = Mix { volume: 0.15, hearing_range: 40.0 };

/// Marks the sound of a ship's thrusters.
#[derive(Component)]
struct EngineSound;

/// A sound that runs as long as its source exists, as loud as the source is working.
#[derive(Component, Clone, Copy, Debug)]
enum LoopSound {
    /// A ship's or grappler's tractor beam.
    TractorBeam,
    /// A seeker homing in.
    SeekerWhine,
}

impl LoopSound {
    const ALL: [Self; 2] = [Self::TractorBeam, Self::SeekerWhine];

    fn mix(self) -> Mix {
        match self {
            Self::TractorBeam => Mix { volume: 0.35, hearing_range: 30.0 },
            Self::SeekerWhine => Mix { volume: 0.4, hearing_range: 35.0 },
        }
    }

    fn synthesize(self, rate: u32) -> Vec<f32> {
        match self {
            Self::TractorBeam => synth::tractor_beam(rate),
            Self::SeekerWhine => synth::seeker_whine(rate),
        }
    }
}

/// A sound played once where something happens.
#[derive(Clone, Copy, Debug)]
enum OneShotSound {
    Shot,
    Explosion,
    ShieldHit,
    ShieldBreak,
}

impl OneShotSound {
    const ALL: [Self; 4] = [Self::Shot, Self::Explosion, Self::ShieldHit, Self::ShieldBreak];

    fn mix(self) -> Mix {
        match self {
            Self::Shot => Mix { volume: 0.4, hearing_range: 60.0 },
            Self::Explosion => Mix { volume: 1.0, hearing_range: 120.0 },
            Self::ShieldHit => Mix { volume: 0.5, hearing_range: 40.0 },
            Self::ShieldBreak => Mix { volume: 0.7, hearing_range: 50.0 },
        }
    }

    fn synthesize(self, rate: u32) -> Vec<f32> {
        match self {
            Self::Shot => synth::shot(rate),
            Self::Explosion => synth::explosion(rate),
            Self::ShieldHit => synth::shield_hit(rate),
            Self::ShieldBreak => synth::shield_break(rate),
        }
    }
}

/// Loops and one-shots play in separate pools, so the loops, which hold their sampler
/// for as long as their source lives, never crowd out a shot or an explosion. Engines have
/// their own, for their thruster node.
#[derive(PoolLabel, Debug, Clone, PartialEq, Eq, Hash)]
struct EnginePool;

#[derive(PoolLabel, Debug, Clone, PartialEq, Eq, Hash)]
struct LoopPool;

#[derive(PoolLabel, Debug, Clone, PartialEq, Eq, Hash)]
struct OneShotPool;

fn spawn_pools(mut commands: Commands) {
    commands.spawn((SamplerPool(EnginePool), PoolSize(8..=32), sample_effects![ThrusterNode::default(), SpatialBasicNode::default()]));
    commands.spawn((SamplerPool(LoopPool), PoolSize(16..=64), sample_effects![SpatialBasicNode::default()]));
    commands.spawn((SamplerPool(OneShotPool), PoolSize(16..=32), sample_effects![SpatialBasicNode::default()]));
}

/// The synthesized sounds, indexed like `LoopSound::ALL` and `OneShotSound::ALL`, and the
/// noise the engines shape. Absent without an audio output: then nothing plays.
#[derive(Resource)]
struct SoundSamples {
    engine_noise: Handle<AudioSample>,
    loops: Vec<Handle<AudioSample>>,
    one_shots: Vec<Handle<AudioSample>>,
}

impl SoundSamples {
    fn looped(&self, sound: LoopSound) -> Handle<AudioSample> {
        self.loops[sound as usize].clone()
    }

    fn one_shot(&self, sound: OneShotSound) -> Handle<AudioSample> {
        self.one_shots[sound as usize].clone()
    }
}

fn synthesize_samples(sample_rate: Res<SampleRate>, mut samples: ResMut<Assets<AudioSample>>, mut commands: Commands) {
    let hertz = sample_rate.get();
    let mut add = |data: Vec<f32>, channels: NonZeroUsize| {
        let resource = InterleavedResourceF32 { data, channels, sample_rate: Some(hertz) };
        samples.add(AudioSample::new(resource, hertz))
    };
    let engine_noise = add(synth::stereo_noise(hertz.get()), NonZeroUsize::new(2).expect("stereo is two channels"));
    let loops = LoopSound::ALL.map(|sound| add(sound.synthesize(hertz.get()), NonZeroUsize::MIN));
    let one_shots = OneShotSound::ALL.map(|sound| add(sound.synthesize(hertz.get()), NonZeroUsize::MIN));
    commands.insert_resource(SoundSamples { engine_noise, loops: loops.into(), one_shots: one_shots.into() });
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

fn follow_ships(mut ears: Query<(&Ears, &mut Transform)>, ships: Query<&Position>) {
    for (ears, mut transform) in &mut ears {
        if let Ok(position) = ships.get(ears.ship) {
            transform.translation = position.0.extend(0.0);
        }
    }
}

fn spawn_loop(commands: &mut Commands, samples: &SoundSamples, source: Entity, sound: LoopSound) {
    commands.entity(source).with_child((
        Name::new("Loop sound"),
        sound,
        LoopPool,
        SamplePlayer::new(samples.looped(sound)).looping(),
        sample_effects![sound.mix().spatial(0.0)],
        Transform::default(),
    ));
}

fn add_engine_loop(add: On<Add<Propulsion>>, samples: Option<Res<SoundSamples>>, mut commands: Commands) {
    if let Some(samples) = samples {
        commands.entity(add.entity).with_child((
            Name::new("Engine sound"),
            EngineSound,
            EnginePool,
            SamplePlayer::new(samples.engine_noise.clone()).looping(),
            sample_effects![ThrusterNode::default(), ENGINE_MIX.spatial(1.0)],
            Transform::default(),
        ));
    }
}

fn add_beam_loop(add: On<Add<TractorBeam>>, samples: Option<Res<SoundSamples>>, mut commands: Commands) {
    if let Some(samples) = samples {
        spawn_loop(&mut commands, &samples, add.entity, LoopSound::TractorBeam);
    }
}

fn add_seeker_loop(add: On<Add<Seeker>>, samples: Option<Res<SoundSamples>>, mut commands: Commands) {
    if let Some(samples) = samples {
        spawn_loop(&mut commands, &samples, add.entity, LoopSound::SeekerWhine);
    }
}

/// How hard a loop's source is working: its volume (`0..=1`) and playback speed.
struct Intensity {
    level: f32,
    speed: f64,
}

impl Intensity {
    const SILENT: Self = Self { level: 0.0, speed: 1.0 };
}

/// How hard a ship's thrusters are working, `0..=1`: turning on the spot takes half as much.
fn thrust(propulsion: &Propulsion) -> f32 {
    (propulsion.linear.length() + 0.5 * propulsion.angular.abs()).min(1.0)
}

/// Sets each engine's thruster node from its ship's propulsion.
fn drive_engines(
    engines: Query<(&ChildOf, &SampleEffects), With<EngineSound>>,
    ships: Query<(&Propulsion, Has<ShipInactive>)>,
    mut thrusters: Query<&mut ThrusterNode>,
) {
    for (child_of, effects) in &engines {
        let Ok((propulsion, inactive)) = ships.get(child_of.parent()) else {
            continue;
        };
        // Not `get_effect_mut`: in bevy_seedling 0.9 it counts every effect in the chain,
        // matching or not, and so fails on any chain longer than one.
        let Some(mut thruster) = thrusters.iter_effects_mut(effects).matched().next() else {
            continue;
        };
        let target = if inactive { 0.0 } else { thrust(propulsion) };
        if thruster.thrust != target {
            thruster.thrust = target;
        }
    }
}

fn beam_intensity(beam: &TractorBeam) -> Intensity {
    match *beam {
        TractorBeam::Idle | TractorBeam::Broken => Intensity::SILENT,
        TractorBeam::Searching { .. } => Intensity { level: 0.7, speed: 1.0 },
        TractorBeam::Attached { tension, .. } => Intensity { level: 0.7 + 0.3 * tension, speed: 1.0 + 0.3 * tension as f64 },
    }
}

fn seeker_intensity(seeker: &Seeker) -> Intensity {
    match seeker {
        Seeker::Hunting { .. } => Intensity { level: 1.0, speed: 1.0 },
        Seeker::Drifting { .. } | Seeker::Spent => Intensity::SILENT,
    }
}

/// Sets each loop's volume and pitch from its source's state.
fn drive_loops(
    mut loops: Query<(&LoopSound, &ChildOf, &SampleEffects, &mut PlaybackSettings)>,
    sources: Query<(Option<&TractorBeam>, Option<&Seeker>, Has<ShipInactive>)>,
    mut spatial: Query<&mut SpatialBasicNode>,
) {
    for (&sound, child_of, effects, mut playback) in &mut loops {
        let Ok((beam, seeker, inactive)) = sources.get(child_of.parent()) else {
            continue;
        };
        let intensity = if inactive {
            Intensity::SILENT
        } else {
            match sound {
                LoopSound::TractorBeam => beam.map_or(Intensity::SILENT, beam_intensity),
                LoopSound::SeekerWhine => seeker.map_or(Intensity::SILENT, seeker_intensity),
            }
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

fn play_one_shot(commands: &mut Commands, samples: &SoundSamples, sound: OneShotSound, at: Vec2, speed: f64) {
    commands.spawn((
        Name::new("One-shot sound"),
        OneShotPool,
        SamplePlayer::new(samples.one_shot(sound)),
        PlaybackSettings::default().with_speed(speed),
        sample_effects![sound.mix().spatial(1.0)],
        Transform::from_translation(at.extend(0.0)),
    ));
}

fn play_shot(add: On<Add<Projectile>>, projectiles: Query<&Position>, samples: Option<Res<SoundSamples>>, mut commands: Commands) {
    let (Some(samples), Ok(position)) = (samples, projectiles.get(add.entity)) else {
        return;
    };
    // A little variation, so a burst doesn't sound mechanical.
    let speed = 0.95 + (add.entity.to_bits() % 7) as f64 * 0.015;
    play_one_shot(&mut commands, &samples, OneShotSound::Shot, position.0, speed);
}

fn play_ship_explosion(add: On<Add<ShipInactive>>, ships: Query<&ShipInactive>, samples: Option<Res<SoundSamples>>, mut commands: Commands) {
    let (Some(samples), Ok(&inactive)) = (samples, ships.get(add.entity)) else {
        return;
    };
    match inactive {
        // Deeper than a mine or seeker going off.
        ShipInactive::Destroyed { at, .. } => play_one_shot(&mut commands, &samples, OneShotSound::Explosion, at, 0.8),
        ShipInactive::Aboard | ShipInactive::Extracted { .. } => {}
    }
}

fn play_sim_explosions(explosions: Query<&Position, Added<Explosion>>, samples: Option<Res<SoundSamples>>, mut commands: Commands) {
    let Some(samples) = samples else { return };
    for position in &explosions {
        play_one_shot(&mut commands, &samples, OneShotSound::Explosion, position.0, 1.0);
    }
}

fn play_shield_impacts(
    mut impacts: MessageReader<ShieldImpact>,
    ships: Query<&Position>,
    samples: Option<Res<SoundSamples>>,
    mut commands: Commands,
) {
    let Some(samples) = samples else {
        impacts.clear();
        return;
    };
    for &impact in impacts.read() {
        let (ship, sound) = match impact {
            ShieldImpact::Hit { ship } => (ship, OneShotSound::ShieldHit),
            ShieldImpact::Break { ship } => (ship, OneShotSound::ShieldBreak),
        };
        if let Ok(position) = ships.get(ship) {
            play_one_shot(&mut commands, &samples, sound, position.0, 1.0);
        }
    }
}
