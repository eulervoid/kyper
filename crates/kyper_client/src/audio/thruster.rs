//! The thrusters' sound, shaped live from noise: a port of `tools/sound/thruster.scm`.
//!
//! Each ship's engine is a [`ThrusterNode`] of its own, which makes noise and shapes it by
//! how hard the ship is thrusting. Two layers share the range:
//!
//! - the hiss, of gas leaving a tank: white noise through a band high up, loudest at
//!   light thrust and thinning out as the burn takes over; the more thrust, the lower and
//!   wider the band;
//! - the swoosh, of the burn: pink and brown noise under a lowpass that opens
//!   with the thrust, through a soft comb whose pitch sways slowly and differently in each
//!   ear, with a rumble under it. It comes in late, so a touch of thrust is all hiss and
//!   full burn is mostly swoosh.
//!
//! The thrust is followed by a glide that rises in 150 ms and falls in 180 ms, so bursts
//! swell and fade instead of clicking on and off. The filters, noise colours, comb and glide
//! are cordial's, so the game sounds as the patch does.

use std::f32::consts::{LN_10, PI, TAU};

use bevy::prelude::*;
use firewheel::{
    channel_config::{ChannelConfig, ChannelCount},
    diff::{Diff, Patch},
    event::ProcEvents,
    node::{
        AudioNode, AudioNodeInfo, AudioNodeProcessor, ConstructProcessorContext, EmptyConfig,
        NodeError, ProcBuffers, ProcExtra, ProcInfo, ProcessStatus,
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
            .channel_config(ChannelConfig {
                num_inputs: ChannelCount::ZERO,
                num_outputs: ChannelCount::STEREO,
            }))
    }

    fn construct_processor(
        &self,
        _config: &Self::Configuration,
        context: ConstructProcessorContext,
    ) -> Result<impl AudioNodeProcessor, NodeError> {
        Ok(ThrusterProcessor {
            params: *self,
            thruster: Thruster::new(context.stream_info.sample_rate.get() as f32),
        })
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

    fn process(
        &mut self,
        info: &ProcInfo,
        ProcBuffers { outputs, .. }: ProcBuffers,
        _extra: &mut ProcExtra,
    ) -> ProcessStatus {
        let target = self.params.thrust.clamp(0.0, 1.0);
        if target == 0.0 && self.thruster.is_silent() {
            return ProcessStatus::ClearAllOutputs;
        }
        let (left, right) = outputs.split_at_mut(1);
        for frame in 0..info.frames {
            let [out_left, out_right] = self.thruster.next(target);
            left[0][frame] = out_left;
            right[0][frame] = out_right;
        }
        ProcessStatus::OutputsModified
    }
}

/// Seconds the thrust takes to glide up to a new value, and down to one.
const RISE: f32 = 0.15;
const FALL: f32 = 0.18;

/// The hiss's band centre (Hz) at no thrust and at full thrust, and its q at each.
const HISS_CENTRE: (f32, f32) = (4500.0, 2000.0);
const HISS_Q: (f32, f32) = (1.2, 0.6);
/// The highpass under the hiss (Hz), and how wide it is kept (0 mono, 1 as it is).
const HISS_HIGHPASS: f32 = 900.0;
const HISS_WIDTH: f32 = 0.6;
const HISS_LEVEL: f32 = 0.8;

/// The swoosh's lowpass cutoff (Hz) at no thrust and at full thrust, and its q.
const SWOOSH_CUTOFF: (f32, f32) = (150.0, 1600.0);
const SWOOSH_Q: f32 = 0.8;
/// The comb's pitch (Hz) at no thrust and at full thrust, and the seconds it rings for.
const COMB_PITCH: (f32, f32) = (70.0, 130.0);
const COMB_DECAY: f32 = 0.06;
/// How far each ear's LFO sways the comb's pitch, either way.
const COMB_SWAY: f32 = 0.06;
/// Each ear's LFO: rate (Hz) and starting phase (cycles).
const EAR_LFOS: [(f32, f32); 2] = [(0.11, 0.0), (0.07, 0.4)];
/// The swoosh's mix: the lowpassed noise, and the comb's ringing of it.
const SWOOSH_DRY: f32 = 0.55;
const SWOOSH_COMB: f32 = 0.12;
/// The rumble's lowpass (Hz) and level.
const RUMBLE_CUTOFF: f32 = 70.0;
const RUMBLE_LEVEL: f32 = 1.5;

/// The highpass on the whole sound (Hz), and the level it is softly clamped to.
const OUTPUT_HIGHPASS: f32 = 30.0;
const OUTPUT_CEILING: f32 = 0.95;

/// An SVF's q that doesn't resonate.
const FLAT_Q: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// The DSP of one [`ThrusterNode`], frame by frame.
struct Thruster {
    rate: f32,
    thrust: Glide,
    /// The thrust the moving coefficients were worked out for, and them.
    tuned: Option<(f32, Tuning)>,
    hiss_highpass: SvfCoefficients,
    rumble_lowpass: SvfCoefficients,
    output_highpass: SvfCoefficients,
    rumble_noise: BrownNoise,
    rumble: Svf,
    ears: [Ear; 2],
}

/// The coefficients that move with the thrust.
#[derive(Clone, Copy)]
struct Tuning {
    hiss_band: SvfCoefficients,
    hiss_gain: f32,
    swoosh_lowpass: SvfCoefficients,
    swoosh_gain: f32,
    comb_pitch: f32,
}

impl Tuning {
    fn new(thrust: f32, rate: f32) -> Self {
        Self {
            hiss_band: SvfCoefficients::new(
                SvfMode::Band,
                exponential(thrust, HISS_CENTRE),
                linear(thrust, HISS_Q),
                rate,
            ),
            // Loudest around a third of the way up, still there at full burn.
            hiss_gain: HISS_LEVEL * thrust.powf(0.6) * (1.0 - 0.85 * thrust),
            swoosh_lowpass: SvfCoefficients::new(
                SvfMode::Low,
                exponential(thrust, SWOOSH_CUTOFF),
                SWOOSH_Q,
                rate,
            ),
            // Comes in late: hardly any at a touch of thrust.
            swoosh_gain: thrust.powf(1.7),
            comb_pitch: linear(thrust, COMB_PITCH),
        }
    }
}

/// What a thruster does for one ear.
struct Ear {
    white: WhiteNoise,
    hiss_band: Svf,
    hiss_highpass: Svf,
    pink: PinkNoise,
    brown: BrownNoise,
    swoosh_lowpass: Svf,
    comb: Comb,
    lfo: Lfo,
    output_highpass: Svf,
}

impl Thruster {
    fn new(rate: f32) -> Self {
        let seeds = [
            [0xe161_7e01, 0x9b1c_0a01, 0x3e5d_0b02],
            [0x5e7e_0e02, 0x71f2_0c03, 0x0d4a_0d04],
        ];
        let ears = std::array::from_fn(|ear| {
            let [white, pink, brown] = seeds[ear];
            Ear {
                white: WhiteNoise(white),
                hiss_band: Svf::default(),
                hiss_highpass: Svf::default(),
                pink: PinkNoise::new(pink),
                brown: BrownNoise::new(brown, rate),
                swoosh_lowpass: Svf::default(),
                comb: Comb::new(rate),
                lfo: Lfo::new(EAR_LFOS[ear], rate),
                output_highpass: Svf::default(),
            }
        });
        Self {
            rate,
            thrust: Glide::Still(0.0),
            tuned: None,
            hiss_highpass: SvfCoefficients::new(SvfMode::High, HISS_HIGHPASS, FLAT_Q, rate),
            rumble_lowpass: SvfCoefficients::new(SvfMode::Low, RUMBLE_CUTOFF, FLAT_Q, rate),
            output_highpass: SvfCoefficients::new(SvfMode::High, OUTPUT_HIGHPASS, FLAT_Q, rate),
            rumble_noise: BrownNoise::new(0x5a7e_0e05, rate),
            rumble: Svf::default(),
            ears,
        }
    }

    fn is_silent(&self) -> bool {
        matches!(self.thrust, Glide::Still(thrust) if thrust == 0.0)
    }

    fn next(&mut self, target: f32) -> [f32; 2] {
        let thrust = self.thrust.step(target, 1.0 / self.rate);
        let tuning = match self.tuned {
            Some((tuned, tuning)) if tuned == thrust => tuning,
            _ => {
                self.tuned
                    .insert((thrust, Tuning::new(thrust, self.rate)))
                    .1
            }
        };

        let rumble = RUMBLE_LEVEL
            * self
                .rumble
                .tick(&self.rumble_lowpass, self.rumble_noise.next());

        let mut hiss = [0.0; 2];
        let mut swoosh = [0.0; 2];
        for (ear, (hiss, swoosh)) in self
            .ears
            .iter_mut()
            .zip(hiss.iter_mut().zip(swoosh.iter_mut()))
        {
            let gas = ear.white.next();
            *hiss = ear.hiss_highpass.tick(
                &self.hiss_highpass,
                ear.hiss_band.tick(&tuning.hiss_band, gas),
            );

            let body = ear.pink.next() + ear.brown.next();
            let lowpassed = ear.swoosh_lowpass.tick(&tuning.swoosh_lowpass, body);
            let sway = COMB_SWAY * ear.lfo.next();
            let ringing = ear.comb.tick(lowpassed, tuning.comb_pitch * (1.0 + sway));
            *swoosh = SWOOSH_DRY * lowpassed + SWOOSH_COMB * ringing + rumble;
        }

        // Narrow the hiss: keep its middle, scale its side.
        let middle = 0.5 * (hiss[0] + hiss[1]);
        let side = 0.5 * HISS_WIDTH * (hiss[0] - hiss[1]);
        let hiss = [middle + side, middle - side];

        let mut output = [0.0; 2];
        for (ear, (output, (hiss, swoosh))) in self
            .ears
            .iter_mut()
            .zip(output.iter_mut().zip(hiss.into_iter().zip(swoosh)))
        {
            let mixed = tuning.hiss_gain * hiss + tuning.swoosh_gain * swoosh;
            let highpassed = ear.output_highpass.tick(&self.output_highpass, mixed);
            *output = OUTPUT_CEILING * (highpassed / OUTPUT_CEILING).tanh();
        }
        output
    }
}

/// `lo` to `hi` as `share` goes from 0 to 1.
fn linear(share: f32, (lo, hi): (f32, f32)) -> f32 {
    lo + (hi - lo) * share
}

/// `lo` to `hi` as `share` goes from 0 to 1, by the same ratio for each step, as pitch moves.
fn exponential(share: f32, (lo, hi): (f32, f32)) -> f32 {
    lo * (hi / lo).powf(share)
}

/// How far a glide bends: it starts fast and slows into its target, as far as a fall of 60 dB.
const BEND: f32 = LN_10 * 3.0;

/// A value that glides to each new target, from where it is, in [`RISE`] or [`FALL`]
/// seconds, starting fast and slowing into it (cordial's `smooth` with a curve of 1).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Glide {
    Still(f32),
    Moving {
        from: f32,
        to: f32,
        elapsed: f32,
        time: f32,
    },
}

impl Glide {
    fn value(self) -> f32 {
        match self {
            Glide::Still(value) => value,
            Glide::Moving {
                from,
                to,
                elapsed,
                time,
            } => from + (to - from) * ((-BEND * elapsed / time).exp_m1() / (-BEND).exp_m1()),
        }
    }

    fn target(self) -> f32 {
        match self {
            Glide::Still(value) | Glide::Moving { to: value, .. } => value,
        }
    }

    /// Where it is `seconds` later, gliding to `target`.
    fn step(&mut self, target: f32, seconds: f32) -> f32 {
        if target != self.target() {
            let from = self.value();
            *self = if target == from {
                Glide::Still(target)
            } else {
                Glide::Moving {
                    from,
                    to: target,
                    elapsed: 0.0,
                    time: if target > from { RISE } else { FALL },
                }
            };
        }
        if let Glide::Moving {
            to, elapsed, time, ..
        } = self
        {
            *elapsed += seconds;
            if *elapsed >= *time {
                *self = Glide::Still(*to);
            }
        }
        self.value()
    }
}

/// A sine LFO around 0, from -1 to 1, rising from its starting phase.
struct Lfo {
    step: f32,
    phase: f32,
}

impl Lfo {
    fn new((hertz, phase): (f32, f32), rate: f32) -> Self {
        Self {
            step: hertz / rate,
            phase,
        }
    }

    fn next(&mut self) -> f32 {
        let value = (TAU * self.phase).sin();
        self.phase = (self.phase + self.step).fract();
        value
    }
}

/// The comb's lowest pitch (Hz), which sets how long its line is.
const COMB_LOWEST: f32 = 20.0;

/// A feedback comb ringing at `pitch` and its harmonics, falling 60 dB in [`COMB_DECAY`]:
/// `y[n] = x[n] + g·y[n - rate/pitch]`, read between frames linearly.
struct Comb {
    rate: f32,
    line: Vec<f32>,
    write: usize,
}

impl Comb {
    fn new(rate: f32) -> Self {
        Self {
            rate,
            line: vec![0.0; (rate / COMB_LOWEST) as usize + 2],
            write: 0,
        }
    }

    fn tick(&mut self, input: f32, pitch: f32) -> f32 {
        let length = self.line.len();
        let period = (self.rate / pitch).clamp(3.0, (length - 2) as f32);
        let feedback = 10f32.powf(-3.0 / (pitch * COMB_DECAY));
        let back = period.floor() as usize;
        let between = period - back as f32;
        let newer = self.line[(self.write + length - back) % length];
        let older = self.line[(self.write + length - back - 1) % length];
        let output = input + feedback * (newer + (older - newer) * between);
        self.line[self.write] = output;
        self.write = (self.write + 1) % length;
        output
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

/// Pink noise, -3 dB an octave: Paul Kellet's filter of white noise, scaled as cordial does.
struct PinkNoise {
    white: WhiteNoise,
    poles: [f32; 7],
}

impl PinkNoise {
    fn new(seed: u32) -> Self {
        Self {
            white: WhiteNoise(seed),
            poles: [0.0; 7],
        }
    }

    fn next(&mut self) -> f32 {
        let white = self.white.next();
        let poles = &mut self.poles;
        poles[0] = 0.99886 * poles[0] + white * 0.0555179;
        poles[1] = 0.99332 * poles[1] + white * 0.0750759;
        poles[2] = 0.96900 * poles[2] + white * 0.153_852;
        poles[3] = 0.86650 * poles[3] + white * 0.3104856;
        poles[4] = 0.55000 * poles[4] + white * 0.5329522;
        poles[5] = -0.7616 * poles[5] - white * 0.0168980;
        let pink = poles.iter().sum::<f32>() + white * 0.5362;
        poles[6] = white * 0.115926;
        (pink * 0.11).clamp(-1.0, 1.0)
    }
}

/// Brown noise, -6 dB an octave: white noise through a leaky integrator, leaking below
/// 10 Hz, scaled as cordial does.
struct BrownNoise {
    white: WhiteNoise,
    state: f32,
    leak: f32,
    feed: f32,
}

impl BrownNoise {
    fn new(seed: u32, rate: f32) -> Self {
        let leak = (-TAU * 10.0 / rate).exp();
        Self {
            white: WhiteNoise(seed),
            state: 0.0,
            leak,
            feed: 0.25 * (3.0 * (1.0 - leak * leak)).sqrt(),
        }
    }

    fn next(&mut self) -> f32 {
        self.state = (self.leak * self.state + self.feed * self.white.next()).clamp(-1.0, 1.0);
        self.state
    }
}

/// What an SVF puts out.
#[derive(Clone, Copy)]
enum SvfMode {
    Low,
    High,
    /// 0 dB at the centre.
    Band,
}

/// A state-variable filter (Simper's trapezoidal design), stable while its cutoff moves.
#[derive(Default)]
struct Svf {
    ic1: f32,
    ic2: f32,
}

#[derive(Clone, Copy)]
struct SvfCoefficients {
    a1: f32,
    a2: f32,
    a3: f32,
    /// How much of the input, the band and the low go out.
    mix: [f32; 3],
}

impl SvfCoefficients {
    fn new(mode: SvfMode, cutoff: f32, q: f32, rate: f32) -> Self {
        let g = (PI * cutoff.clamp(1.0, 0.49 * rate) / rate).tan();
        let k = 1.0 / q;
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let mix = match mode {
            SvfMode::Low => [0.0, 0.0, 1.0],
            SvfMode::High => [1.0, -k, -1.0],
            SvfMode::Band => [0.0, k, 0.0],
        };
        Self {
            a1,
            a2,
            a3: g * a2,
            mix,
        }
    }
}

impl Svf {
    fn tick(&mut self, coefficients: &SvfCoefficients, input: f32) -> f32 {
        let SvfCoefficients { a1, a2, a3, mix } = *coefficients;
        let v3 = input - self.ic2;
        let v1 = a1 * self.ic1 + a2 * v3;
        let v2 = self.ic2 + a2 * self.ic1 + a3 * v3;
        self.ic1 = 2.0 * v1 - self.ic1;
        self.ic2 = 2.0 * v2 - self.ic2;
        mix[0] * input + mix[1] * v1 + mix[2] * v2
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;

    /// Renders `seconds` of the thruster at a steady `thrust`, after half a second to settle.
    fn render(thrust: f32, seconds: f32) -> Vec<[f32; 2]> {
        let mut thruster = Thruster::new(RATE);
        for _ in 0..(RATE * 0.5) as usize {
            thruster.next(thrust);
        }
        (0..(RATE * seconds) as usize)
            .map(|_| thruster.next(thrust))
            .collect()
    }

    fn rms(samples: impl Iterator<Item = f32>) -> f32 {
        let (sum, count) = samples.fold((0.0, 0), |(sum, count), sample| {
            (sum + sample * sample, count + 1)
        });
        (sum / count as f32).sqrt()
    }

    #[test]
    fn louder_with_more_thrust_and_never_clipping() {
        let levels: Vec<f32> = [0.1, 0.5, 1.0]
            .map(|thrust| rms(render(thrust, 1.0).into_iter().map(|[left, _]| left)))
            .into();
        assert!(
            levels.windows(2).all(|pair| pair[0] < pair[1]),
            "{levels:?}"
        );
        assert!(levels[2] > 0.1 && levels[2] < 0.5, "{levels:?}");
        assert!(
            render(1.0, 1.0)
                .iter()
                .flatten()
                .all(|sample| sample.is_finite() && sample.abs() < 1.0)
        );
    }

    #[test]
    fn the_ears_differ() {
        let frames = render(1.0, 1.0);
        let difference = rms(frames.iter().map(|[left, right]| left - right));
        let level = rms(frames.iter().map(|[left, _]| *left));
        assert!(
            difference > 0.5 * level,
            "difference {difference} vs level {level}"
        );
    }

    #[test]
    fn falls_silent_without_thrust() {
        let mut thruster = Thruster::new(RATE);
        for _ in 0..RATE as usize {
            thruster.next(1.0);
        }
        for _ in 0..(RATE * FALL) as usize + 2 {
            thruster.next(0.0);
        }
        assert!(thruster.is_silent());
    }

    #[test]
    fn glides_up_in_the_rise_time() {
        let mut glide = Glide::Still(0.0);
        let step = 1.0 / RATE;
        let early = (0..(RATE * RISE * 0.1) as usize)
            .map(|_| glide.step(1.0, step))
            .last()
            .unwrap();
        assert!(early > 0.4 && early < 0.6, "{early}");
        for _ in 0..(RATE * RISE) as usize {
            glide.step(1.0, step);
        }
        assert_eq!(glide, Glide::Still(1.0));
    }
}
