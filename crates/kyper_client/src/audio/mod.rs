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
//! Most sounds are synthesized at startup ([`synth`]), at the output's sample rate, and
//! the thrusters' roar is shaped live from noise ([`thruster`]). The cannon plays
//! placeholder recordings from Kenney's CC0 Sci-Fi Sounds (`assets/sounds/kenney`).

mod synth;
mod thruster;

use std::num::NonZeroUsize;

use avian2d::prelude::Position;
use bevy::{ecs::query::QueryData, prelude::*};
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
        .add_systems(Startup, (spawn_pools, load_sound_files))
        .add_systems(
            Update,
            synthesize_samples.run_if(resource_exists::<SampleRate>).run_if(not(resource_exists::<SoundSamples>)),
        )
        .add_systems(Update, ((follow_ships, start_and_stop_loops, drive_loops).chain(), play_shield_impacts, play_sim_explosions))
        .add_observer(add_listener)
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

/// A sound that plays while its source works and is within hearing range of some
/// [`Ears`], as loud as the source works. It holds a sampler only then: a loop that falls
/// quiet gives its voice back.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
enum LoopSound {
    /// A ship's thrusters: stereo noise through its [`ThrusterNode`].
    Engine,
    /// A ship's, grappler's or scavenger's tractor beam.
    TractorBeam,
    /// A seeker homing in.
    SeekerWhine,
}

impl LoopSound {
    const ALL: [Self; 3] = [Self::Engine, Self::TractorBeam, Self::SeekerWhine];

    fn mix(self) -> Mix {
        match self {
            Self::Engine => Mix { volume: 0.15, hearing_range: NoiseKind::Engine.hearing_range() },
            Self::TractorBeam => Mix { volume: 0.35, hearing_range: NoiseKind::TractorBeam.hearing_range() },
            Self::SeekerWhine => Mix { volume: 0.4, hearing_range: 35.0 },
        }
    }

    /// The sample and its number of channels.
    fn synthesize(self, rate: u32) -> (Vec<f32>, NonZeroUsize) {
        match self {
            Self::Engine => (synth::stereo_noise(rate), NonZeroUsize::new(2).expect("stereo is two channels")),
            Self::TractorBeam => (synth::tractor_beam(rate), NonZeroUsize::MIN),
            Self::SeekerWhine => (synth::seeker_whine(rate), NonZeroUsize::MIN),
        }
    }
}

/// A cannon shot: one of [`SoundFiles::shots`].
const SHOT_MIX: Mix = Mix { volume: 0.5, hearing_range: NoiseKind::Shot.hearing_range() };

/// A synthesized sound played once where something happens.
#[derive(Clone, Copy, Debug)]
enum OneShotSound {
    Explosion,
    ShieldHit,
    ShieldBreak,
}

impl OneShotSound {
    const ALL: [Self; 3] = [Self::Explosion, Self::ShieldHit, Self::ShieldBreak];

    fn mix(self) -> Mix {
        match self {
            Self::Explosion => Mix { volume: 1.0, hearing_range: NoiseKind::Explosion.hearing_range() },
            Self::ShieldHit => Mix { volume: 0.5, hearing_range: 40.0 },
            Self::ShieldBreak => Mix { volume: 0.7, hearing_range: NoiseKind::ShieldBreak.hearing_range() },
        }
    }

    fn synthesize(self, rate: u32) -> Vec<f32> {
        match self {
            Self::Explosion => synth::explosion(rate),
            Self::ShieldHit => synth::shield_hit(rate),
            Self::ShieldBreak => synth::shield_break(rate),
        }
    }
}

/// Loops and one-shots play in separate pools, so the loops, which hold their sampler
/// for as long as their source is heard, never crowd out a shot or an explosion. Engines
/// have their own, for their thruster node.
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

/// The synthesized sounds, indexed like `LoopSound::ALL` and `OneShotSound::ALL`. Absent
/// without an audio output: then nothing plays.
#[derive(Resource)]
struct SoundSamples {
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
    let loops = LoopSound::ALL.map(|sound| {
        let (data, channels) = sound.synthesize(hertz.get());
        add(data, channels)
    });
    let one_shots = OneShotSound::ALL.map(|sound| add(sound.synthesize(hertz.get()), NonZeroUsize::MIN));
    commands.insert_resource(SoundSamples { loops: loops.into(), one_shots: one_shots.into() });
}

/// The recorded sounds, loaded at startup.
#[derive(Resource)]
struct SoundFiles {
    /// Variations of a cannon shot, one picked for each.
    shots: [Handle<AudioSample>; 5],
}

fn load_sound_files(assets: Res<AssetServer>, mut commands: Commands) {
    let shots = std::array::from_fn(|index| assets.load(format!("sounds/kenney/laserSmall_{index:03}.ogg")));
    commands.insert_resource(SoundFiles { shots });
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
    const SILENT: Self = Self { level: 0.0, speed: 1.0 };
}

/// What can make a loop sound.
#[derive(QueryData)]
struct LoopSource {
    position: &'static Position,
    propulsion: Option<&'static Propulsion>,
    beam: Option<&'static TractorBeam>,
    seeker: Option<&'static Seeker>,
    inactive: Has<ShipInactive>,
}

impl LoopSourceItem<'_, '_> {
    /// How hard the source works the part that makes `sound`, if it has one.
    fn intensity(&self, sound: LoopSound) -> Option<Intensity> {
        let intensity = match sound {
            LoopSound::Engine => self.propulsion.map(|propulsion| Intensity { level: thrust(propulsion), speed: 1.0 }),
            LoopSound::TractorBeam => self.beam.map(beam_intensity),
            LoopSound::SeekerWhine => self.seeker.map(seeker_intensity),
        }?;
        Some(if self.inactive { Intensity::SILENT } else { intensity })
    }
}

/// How hard a ship's thrusters are working, `0..=1`: turning on the spot takes half as much.
fn thrust(propulsion: &Propulsion) -> f32 {
    (propulsion.linear.length() + 0.5 * propulsion.angular.abs()).min(1.0)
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
        // Lower and quieter: it is looking, not closing in.
        Seeker::Searching { .. } => Intensity { level: 0.6, speed: 0.8 },
        Seeker::Drifting { .. } | Seeker::Spent => Intensity::SILENT,
    }
}

/// Starts each loop when its source becomes audible, and stops it once it has been quiet
/// for [`LOOP_HOLD`].
fn start_and_stop_loops(
    sources: Query<(Entity, LoopSource, Option<&Children>)>,
    mut loops: Query<(&LoopSound, &mut QuietFor)>,
    ears: Query<&Transform, With<Ears>>,
    samples: Option<Res<SoundSamples>>,
    time: Res<Time>,
    mut commands: Commands,
) {
    let Some(samples) = samples else { return };
    for (source, state, children) in &sources {
        for sound in LoopSound::ALL {
            let Some(intensity) = state.intensity(sound) else {
                continue;
            };
            let hearing_range = sound.mix().hearing_range;
            let audible = intensity.level > 0.0
                && ears.iter().any(|ears| ears.translation.truncate().distance(state.position.0) < hearing_range);
            let playing = children.into_iter().flatten().find(|&&child| loops.get(child).is_ok_and(|(&playing, _)| playing == sound));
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

fn spawn_loop(commands: &mut Commands, samples: &SoundSamples, source: Entity, sound: LoopSound, intensity: &Intensity) {
    let player = (
        Name::new("Loop sound"),
        sound,
        QuietFor::default(),
        SamplePlayer::new(samples.looped(sound)).looping(),
        PlaybackSettings::default().with_speed(intensity.speed),
        Transform::default(),
    );
    let mix = sound.mix();
    let mut source = commands.entity(source);
    match sound {
        LoopSound::Engine => {
            source.with_child((player, EnginePool, sample_effects![ThrusterNode { thrust: intensity.level }, mix.spatial(1.0)]));
        }
        LoopSound::TractorBeam | LoopSound::SeekerWhine => {
            source.with_child((player, LoopPool, sample_effects![mix.spatial(intensity.level)]));
        }
    }
}

/// Sets each loop's volume and pitch from its source's state. The thrusters shape their
/// own loudness and pitch from the thrust.
fn drive_loops(
    mut loops: Query<(&LoopSound, &ChildOf, &SampleEffects, &mut PlaybackSettings)>,
    sources: Query<LoopSource>,
    mut spatial: Query<&mut SpatialBasicNode>,
    mut thrusters: Query<&mut ThrusterNode>,
) {
    for (&sound, child_of, effects, mut playback) in &mut loops {
        let Some(intensity) = sources.get(child_of.parent()).ok().and_then(|source| source.intensity(sound)) else {
            continue;
        };
        match sound {
            LoopSound::Engine => {
                // Not `get_effect_mut`: in bevy_seedling 0.9 it counts every effect in the
                // chain, matching or not, and so fails on any chain longer than one.
                let Some(mut thruster) = thrusters.iter_effects_mut(effects).matched().next() else {
                    continue;
                };
                if thruster.thrust != intensity.level {
                    thruster.thrust = intensity.level;
                }
            }
            LoopSound::TractorBeam | LoopSound::SeekerWhine => {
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

fn play_one_shot(commands: &mut Commands, samples: &SoundSamples, sound: OneShotSound, at: Vec2, speed: f64) {
    play_sample(commands, samples.one_shot(sound), sound.mix(), at, speed);
}

fn play_sample(commands: &mut Commands, sample: Handle<AudioSample>, mix: Mix, at: Vec2, speed: f64) {
    commands.spawn((
        Name::new("One-shot sound"),
        OneShotPool,
        SamplePlayer::new(sample),
        PlaybackSettings::default().with_speed(speed),
        sample_effects![mix.spatial(1.0)],
        Transform::from_translation(at.extend(0.0)),
    ));
}

fn play_shot(
    add: On<Add<Projectile>>,
    projectiles: Query<&Position>,
    samples: Option<Res<SoundSamples>>,
    files: Res<SoundFiles>,
    mut commands: Commands,
) {
    // Without synthesized samples there is no audio output: stay quiet.
    let (Some(_), Ok(position)) = (samples, projectiles.get(add.entity)) else {
        return;
    };
    // A variation and a little speed change per shot, so a burst doesn't sound mechanical.
    let bits = add.entity.to_bits();
    let shot = files.shots[(bits % files.shots.len() as u64) as usize].clone();
    let speed = 0.95 + (bits / 5 % 7) as f64 * 0.015;
    play_sample(&mut commands, shot, SHOT_MIX, position.0, speed);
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

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    /// An app that starts and stops loops, with one pair of ears at the origin.
    fn app() -> App {
        let mut app = App::new();
        app.init_resource::<Time>().add_systems(Update, start_and_stop_loops);
        app.insert_resource(SoundSamples { loops: vec![Handle::default(); 3], one_shots: Vec::new() });
        let ship = app.world_mut().spawn_empty().id();
        app.world_mut().spawn((Ears { ship }, Transform::default()));
        app
    }

    fn voices(app: &mut App) -> Vec<LoopSound> {
        let world = app.world_mut();
        world.query_filtered::<&LoopSound, With<SamplePlayer>>().iter(world).copied().collect()
    }

    fn advance(app: &mut App, seconds: f32) {
        app.world_mut().resource_mut::<Time>().advance_by(Duration::from_secs_f32(seconds));
        app.update();
    }

    #[test]
    fn idle_and_far_away_sources_hold_no_voice() {
        let mut app = app();
        let searching = TractorBeam::Searching { direction: Vec2::X };
        app.world_mut().spawn((Position::default(), Propulsion::default(), TractorBeam::Idle));
        app.world_mut().spawn((Position::from_xy(50.0, 0.0), searching));
        app.world_mut().spawn((Position::from_xy(10.0, 0.0), searching, ShipInactive::Aboard));
        advance(&mut app, 0.1);
        assert_eq!(voices(&mut app), []);

        app.world_mut().spawn((Position::from_xy(10.0, 0.0), searching));
        advance(&mut app, 0.1);
        assert_eq!(voices(&mut app), [LoopSound::TractorBeam]);
    }

    #[test]
    fn a_loop_gives_its_voice_back_once_quiet() {
        let mut app = app();
        let beam = app.world_mut().spawn((Position::default(), TractorBeam::Searching { direction: Vec2::X })).id();
        advance(&mut app, 0.1);
        assert_eq!(voices(&mut app), [LoopSound::TractorBeam]);

        *app.world_mut().get_mut::<TractorBeam>(beam).unwrap() = TractorBeam::Idle;
        advance(&mut app, 0.5 * LOOP_HOLD);
        assert_eq!(voices(&mut app), [LoopSound::TractorBeam], "held through a short pause");
        advance(&mut app, 0.6 * LOOP_HOLD);
        assert_eq!(voices(&mut app), []);
    }
}
