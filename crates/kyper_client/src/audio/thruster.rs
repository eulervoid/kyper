//! The thrusters' roar, shaped live from noise.
//!
//! Each ship's engine plays stereo white noise into a [`ThrusterNode`], which shapes it by
//! how hard the ship is thrusting:
//!
//! - a resonant low-pass opens from a dull rumble at a touch of thrust to a hissing roar at
//!   full burn;
//! - a short feedback comb colours it with a row of resonances, and its delay drifts on slow
//!   LFOs that differ between the ears, so the resonances sweep and swirl like a jet's and
//!   the sound spreads across both channels;
//! - a slow random flutter in the level stands in for an uneven burn.
//!
//! The level follows the thrust with a short attack and a longer release, so bursts of
//! thrust swell and fade instead of clicking on and off.

use std::f32::consts::{PI, TAU};

use bevy::prelude::*;
use firewheel::{
    channel_config::{ChannelConfig, ChannelCount},
    diff::{Diff, Patch},
    event::ProcEvents,
    node::{
        AudioNode, AudioNodeInfo, AudioNodeProcessor, ConstructProcessorContext, EmptyConfig, NodeError, ProcBuffers, ProcExtra, ProcInfo,
        ProcessStatus,
    },
};

/// How hard the ship is thrusting, `0..=1`.
#[derive(Diff, Patch, Component, Clone, Copy, Debug, Default)]
pub struct ThrusterNode {
    pub thrust: f32,
}

impl AudioNode for ThrusterNode {
    type Configuration = EmptyConfig;

    fn info(&self, _config: &Self::Configuration) -> Result<AudioNodeInfo, NodeError> {
        Ok(AudioNodeInfo::new()
            .debug_name("thruster")
            .channel_config(ChannelConfig { num_inputs: ChannelCount::STEREO, num_outputs: ChannelCount::STEREO }))
    }

    fn construct_processor(&self, _config: &Self::Configuration, context: ConstructProcessorContext) -> Result<impl AudioNodeProcessor, NodeError> {
        Ok(ThrusterProcessor { params: *self, thruster: Thruster::new(context.stream_info.sample_rate.get() as f32) })
    }
}

struct ThrusterProcessor {
    params: ThrusterNode,
    thruster: Thruster,
}

impl AudioNodeProcessor for ThrusterProcessor {
    fn events(&mut self, _info: &ProcInfo, events: &mut ProcEvents, _extra: &mut ProcExtra) {
        for patch in events.drain_patches::<ThrusterNode>() {
            self.params.apply(patch);
        }
    }

    fn process(&mut self, info: &ProcInfo, ProcBuffers { inputs, outputs }: ProcBuffers, _extra: &mut ProcExtra) -> ProcessStatus {
        let target = self.params.thrust.clamp(0.0, 1.0);
        if target == 0.0 && self.thruster.is_silent() {
            return ProcessStatus::ClearAllOutputs;
        }
        let (left, right) = outputs.split_at_mut(1);
        for frame in 0..info.frames {
            let [out_left, out_right] = self.thruster.next([inputs[0][frame], inputs[1][frame]], target);
            left[0][frame] = out_left;
            right[0][frame] = out_right;
        }
        ProcessStatus::OutputsModified
    }
}

/// Time constants (s) of the level following the thrust.
const ATTACK: f32 = 0.06;
const RELEASE: f32 = 0.18;
/// Below this level the thruster is silent.
const SILENT_LEVEL: f32 = 1e-4;

/// Low-pass cutoff (Hz) at no thrust and how far it opens at full thrust.
const CUTOFF_IDLE: f32 = 160.0;
const CUTOFF_RANGE: f32 = 1100.0;
const LOWPASS_Q: f32 = 0.7;
/// RMS level (`-1..1`) the filtered noise is brought to, whatever the cutoff.
const BODY_LEVEL: f32 = 0.22;

/// The comb's first resonance (Hz) at no thrust and how far it rises at full thrust.
const COMB_PITCH_IDLE: f32 = 95.0;
const COMB_PITCH_RANGE: f32 = 85.0;
/// How much of each pass goes round again.
const COMB_FEEDBACK: f32 = 0.55;
/// Longest the comb's delay gets (s).
const COMB_LONGEST: f32 = 0.025;
/// Each ear's LFOs: (rate in Hz, starting phase in cycles, depth as a share of the delay).
/// Unrelated rates in the two ears, so the stereo picture keeps changing.
const EAR_LFOS: [[(f32, f32, f32); 2]; 2] = [[(0.13, 0.0, 0.3), (0.041, 0.2, 0.18)], [(0.19, 0.5, 0.3), (0.029, 0.7, 0.18)]];

/// The flutter's speed (Hz) and depth (share of the level) at full thrust.
const FLUTTER_CUTOFF: f32 = 7.0;
const FLUTTER_DEPTH: f32 = 0.2;

/// The DSP of one [`ThrusterNode`], frame by frame.
struct Thruster {
    rate: f32,
    attack: f32,
    release: f32,
    /// The thrust as the sound follows it.
    level: f32,
    flutter: Flutter,
    ears: [Ear; 2],
}

impl Thruster {
    fn new(rate: f32) -> Self {
        let longest = (COMB_LONGEST * rate) as usize + 2;
        Self {
            rate,
            attack: one_pole(1.0 / ATTACK, rate),
            release: one_pole(1.0 / RELEASE, rate),
            level: 0.0,
            flutter: Flutter::new(rate),
            ears: EAR_LFOS.map(|lfos| Ear { lowpass: Svf::default(), comb: Comb::new(longest), lfos: lfos.map(Lfo::new) }),
        }
    }

    fn is_silent(&self) -> bool {
        self.level < SILENT_LEVEL
    }

    fn next(&mut self, input: [f32; 2], target: f32) -> [f32; 2] {
        let follow = if target > self.level { self.attack } else { self.release };
        self.level += (target - self.level) * follow;
        let thrust = self.level;

        let cutoff = CUTOFF_IDLE + CUTOFF_RANGE * thrust * thrust;
        let lowpass = SvfCoefficients::lowpass(cutoff, LOWPASS_Q, self.rate);
        let makeup = BODY_LEVEL / lowpassed_noise_rms(cutoff, self.rate);
        let comb_period = self.rate / (COMB_PITCH_IDLE + COMB_PITCH_RANGE * thrust);
        let flutter = 1.0 + FLUTTER_DEPTH * thrust * self.flutter.next();
        let gain = thrust * flutter.max(0.0);

        let mut output = [0.0; 2];
        for (ear, (output, input)) in self.ears.iter_mut().zip(output.iter_mut().zip(input)) {
            let body = makeup * ear.lowpass.tick(&lowpass, input);
            let swing: f32 = ear.lfos.iter_mut().map(|lfo| lfo.next(self.rate)).sum();
            let resonant = ear.comb.tick(body, comb_period * (1.0 + swing));
            // Half dry, half through the comb (normalized so its peaks stay at unity).
            let mixed = 0.5 * body + 0.5 * (1.0 - COMB_FEEDBACK) * resonant;
            *output = (gain * mixed).tanh();
        }
        output
    }
}

/// What a thruster does for one ear.
struct Ear {
    lowpass: Svf,
    comb: Comb,
    lfos: [Lfo; 2],
}

/// A sine LFO: `next` returns its value scaled by its depth.
struct Lfo {
    rate: f32,
    phase: f32,
    depth: f32,
}

impl Lfo {
    fn new((rate, phase, depth): (f32, f32, f32)) -> Self {
        Self { rate, phase, depth }
    }

    fn next(&mut self, sample_rate: f32) -> f32 {
        self.phase = (self.phase + self.rate / sample_rate).fract();
        self.depth * (TAU * self.phase).sin()
    }
}

/// A feedback comb: `y[n] = x[n] + g·y[n - period]`, read between frames linearly.
struct Comb {
    line: Vec<f32>,
    write: usize,
}

impl Comb {
    fn new(length: usize) -> Self {
        Self { line: vec![0.0; length], write: 0 }
    }

    fn tick(&mut self, input: f32, period: f32) -> f32 {
        let length = self.line.len();
        let period = period.clamp(1.0, (length - 2) as f32);
        let back = period.floor() as usize;
        let between = period - back as f32;
        let newer = self.line[(self.write + length - back) % length];
        let older = self.line[(self.write + length - back - 1) % length];
        let output = input + COMB_FEEDBACK * (newer + (older - newer) * between);
        self.line[self.write] = output;
        self.write = (self.write + 1) % length;
        output
    }
}

/// Slow random wobble, about unit RMS: white noise through a one-pole low-pass.
struct Flutter {
    noise: WhiteNoise,
    state: f32,
    coefficient: f32,
    scale: f32,
}

impl Flutter {
    fn new(rate: f32) -> Self {
        // A one-pole low-pass passes white noise at `sqrt(π·fc / rate)` of its RMS.
        let scale = 1.0 / (WHITE_NOISE_RMS * (PI * FLUTTER_CUTOFF / rate).sqrt());
        Self { noise: WhiteNoise(0x7a11_f1a3), state: 0.0, coefficient: one_pole(FLUTTER_CUTOFF, rate), scale }
    }

    fn next(&mut self) -> f32 {
        self.state += (self.noise.next() - self.state) * self.coefficient;
        self.state * self.scale
    }
}

/// Uniform white noise in `-1..1` from a nonzero seed (xorshift).
struct WhiteNoise(u32);

impl WhiteNoise {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as f32 / u32::MAX as f32 * 2.0 - 1.0
    }
}

/// RMS of white noise uniform in `-1..1`.
const WHITE_NOISE_RMS: f32 = 0.577;

/// RMS of uniform white noise through a 2-pole low-pass at `cutoff`: its noise bandwidth is
/// about `π/2·cutoff`.
fn lowpassed_noise_rms(cutoff: f32, rate: f32) -> f32 {
    WHITE_NOISE_RMS * (PI * cutoff / rate).sqrt()
}

/// The share of the way a one-pole smoother moves per frame at `cutoff` (Hz).
fn one_pole(cutoff: f32, rate: f32) -> f32 {
    1.0 - (-TAU * cutoff / rate).exp()
}

/// A state-variable filter (Simper's trapezoidal design), stable while its cutoff moves.
#[derive(Default)]
struct Svf {
    ic1: f32,
    ic2: f32,
}

struct SvfCoefficients {
    a1: f32,
    a2: f32,
    a3: f32,
}

impl SvfCoefficients {
    fn lowpass(cutoff: f32, q: f32, rate: f32) -> Self {
        let g = (PI * cutoff.min(0.45 * rate) / rate).tan();
        let k = 1.0 / q;
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        Self { a1, a2, a3: g * a2 }
    }
}

impl Svf {
    fn tick(&mut self, coefficients: &SvfCoefficients, input: f32) -> f32 {
        let SvfCoefficients { a1, a2, a3 } = *coefficients;
        let v3 = input - self.ic2;
        let v1 = a1 * self.ic1 + a2 * v3;
        let v2 = self.ic2 + a2 * self.ic1 + a3 * v3;
        self.ic1 = 2.0 * v1 - self.ic1;
        self.ic2 = 2.0 * v2 - self.ic2;
        v2
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;

    /// Renders `seconds` of the thruster at a steady `thrust` from white noise, after half
    /// a second to settle.
    fn render(thrust: f32, seconds: f32) -> Vec<[f32; 2]> {
        let mut thruster = Thruster::new(RATE);
        let mut noise = [WhiteNoise(0x1234_5678), WhiteNoise(0x0bad_cafe)];
        let mut white = || noise.each_mut().map(WhiteNoise::next);
        for _ in 0..(RATE * 0.5) as usize {
            thruster.next(white(), thrust);
        }
        (0..(RATE * seconds) as usize).map(|_| thruster.next(white(), thrust)).collect()
    }

    fn rms(samples: impl Iterator<Item = f32>) -> f32 {
        let (sum, count) = samples.fold((0.0, 0), |(sum, count), sample| (sum + sample * sample, count + 1));
        (sum / count as f32).sqrt()
    }

    #[test]
    fn louder_with_more_thrust_and_never_clipping() {
        let levels: Vec<f32> = [0.1, 0.5, 1.0].map(|thrust| rms(render(thrust, 1.0).into_iter().map(|[left, _]| left))).into();
        assert!(levels.windows(2).all(|pair| pair[0] < pair[1]), "{levels:?}");
        assert!(levels[2] > 0.1 && levels[2] < 0.5, "{levels:?}");
        assert!(render(1.0, 1.0).iter().flatten().all(|sample| sample.is_finite() && sample.abs() < 1.0));
    }

    #[test]
    fn the_ears_differ() {
        let frames = render(1.0, 1.0);
        let difference = rms(frames.iter().map(|[left, right]| left - right));
        let level = rms(frames.iter().map(|[left, _]| *left));
        assert!(difference > 0.5 * level, "difference {difference} vs level {level}");
    }

    #[test]
    fn falls_silent_without_thrust() {
        let mut thruster = Thruster::new(RATE);
        for _ in 0..RATE as usize {
            thruster.next([0.5, -0.5], 1.0);
        }
        for _ in 0..(RATE * 3.0) as usize {
            thruster.next([0.5, -0.5], 0.0);
        }
        assert!(thruster.is_silent());
    }
}
