//! The game's sounds, synthesized at startup from noise, sines and envelopes, so there
//! are no audio files to ship. Each function returns mono samples at `rate` Hz, except
//! [`stereo_noise`].
//!
//! Loops repeat seamlessly: their tones fit a whole number of cycles into the loop.

use std::f32::consts::TAU;

/// Peak level every sound is normalized to; the mix sets loudness per sound.
const PEAK: f32 = 0.8;

/// Stereo white noise, a separate stream in each channel, interleaved, for the thrusters
/// to shape ([`super::thruster`]). Unfiltered, so it loops without a seam. 4 s loop.
pub fn stereo_noise(rate: u32) -> Vec<f32> {
    let frames = rate as usize * 4;
    let left = white_noise(frames, 0xe161_7e01);
    let right = white_noise(frames, 0x5e7e_0e02);
    left.into_iter().zip(right).flat_map(|(left, right)| [left, right]).collect()
}

/// Tractor beam: two sines a hertz apart beating against each other, plus an octave. 1 s loop.
pub fn tractor_beam(rate: u32) -> Vec<f32> {
    let frames = rate as usize;
    let samples = (0..frames)
        .map(|frame| {
            let time = frame as f32 / rate as f32;
            (TAU * 220.0 * time).sin() + (TAU * 221.0 * time).sin() + 0.4 * (TAU * 440.0 * time).sin()
        })
        .collect();
    normalized(samples)
}

/// Hunting seeker: a high whine pulsing four times a second. 0.5 s loop.
pub fn seeker_whine(rate: u32) -> Vec<f32> {
    let frames = rate as usize / 2;
    let samples = (0..frames)
        .map(|frame| {
            let time = frame as f32 / rate as f32;
            let pulse = 0.6 + 0.4 * (TAU * 4.0 * time).cos();
            pulse * ((TAU * 900.0 * time).sin() + 0.3 * (TAU * 1800.0 * time).sin())
        })
        .collect();
    normalized(samples)
}

/// Gunshot: a fast falling chirp with a click of noise at the start.
pub fn shot(rate: u32) -> Vec<f32> {
    let frames = (rate as f32 * 0.15) as usize;
    let mut noise = white_noise(frames, 0x5407_0001).into_iter();
    let mut phase = 0.0;
    let samples = (0..frames)
        .map(|frame| {
            let time = frame as f32 / rate as f32;
            let frequency = 250.0 + 1150.0 * (-time * 30.0).exp();
            phase += TAU * frequency / rate as f32;
            let click = noise.next().unwrap_or(0.0) * (-time * 200.0).exp();
            attack(time, 0.002) * (phase.sin() * (-time * 25.0).exp() + 0.5 * click)
        })
        .collect();
    normalized(samples)
}

/// Explosion: a burst of noise whose muffling closes in as it fades, over a low thump.
pub fn explosion(rate: u32) -> Vec<f32> {
    let frames = (rate as f32 * 2.0) as usize;
    let noise = white_noise(frames, 0xb100_0d00);
    let mut filtered = 0.0;
    let samples = (0..frames)
        .map(|frame| {
            let time = frame as f32 / rate as f32;
            let cutoff = 150.0 + 2500.0 * (-time * 4.0).exp();
            filtered += (noise[frame] - filtered) * lowpass_coefficient(cutoff, rate);
            let thump = (TAU * 50.0 * time).sin() * (-time * 5.0).exp();
            attack(time, 0.005) * (filtered * 4.0 * (-time * 2.2).exp() + thump)
        })
        .collect();
    normalized(samples)
}

/// Shield hit: a short metallic ping.
pub fn shield_hit(rate: u32) -> Vec<f32> {
    let frames = (rate as f32 * 0.3) as usize;
    let samples = (0..frames)
        .map(|frame| {
            let time = frame as f32 / rate as f32;
            let tone = (TAU * 620.0 * time).sin() + 0.6 * (TAU * 1490.0 * time).sin();
            attack(time, 0.002) * tone * (-time * 18.0).exp()
        })
        .collect();
    normalized(samples)
}

/// Shield break: a crackle of noise over a falling tone.
pub fn shield_break(rate: u32) -> Vec<f32> {
    let frames = (rate as f32 * 0.6) as usize;
    let noise = white_noise(frames, 0x5b1e_7d00);
    let mut phase = 0.0;
    let samples = (0..frames)
        .map(|frame| {
            let time = frame as f32 / rate as f32;
            let frequency = 100.0 + 700.0 * (-time * 6.0).exp();
            phase += TAU * frequency / rate as f32;
            let crackle = noise[frame] * (-time * 9.0).exp();
            attack(time, 0.003) * (phase.sin() * (-time * 5.0).exp() + 0.7 * crackle)
        })
        .collect();
    normalized(samples)
}

/// Rises linearly over `seconds`, so a sound starts without a click.
fn attack(time: f32, seconds: f32) -> f32 {
    (time / seconds).min(1.0)
}

/// Deterministic white noise in `-1..1` (xorshift).
fn white_noise(frames: usize, seed: u32) -> Vec<f32> {
    let mut state = seed;
    (0..frames)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as f32 / u32::MAX as f32 * 2.0 - 1.0
        })
        .collect()
}

/// One-pole low-pass smoothing per sample for a `cutoff` (Hz).
fn lowpass_coefficient(cutoff: f32, rate: u32) -> f32 {
    1.0 - (-TAU * cutoff / rate as f32).exp()
}

fn normalized(mut samples: Vec<f32>) -> Vec<f32> {
    let peak = samples.iter().fold(0.0f32, |peak, sample| peak.max(sample.abs()));
    if peak > 0.0 {
        samples.iter_mut().for_each(|sample| *sample *= PEAK / peak);
    }
    samples
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    #[test]
    fn sounds_are_normalized_and_finite() {
        for samples in [tractor_beam(RATE), seeker_whine(RATE), shot(RATE), explosion(RATE), shield_hit(RATE), shield_break(RATE)] {
            assert!(samples.iter().all(|sample| sample.is_finite()));
            let peak = samples.iter().fold(0.0f32, |peak, sample| peak.max(sample.abs()));
            assert!((peak - PEAK).abs() < 1e-4, "peak {peak}");
        }
    }

    #[test]
    fn loops_have_no_seam() {
        for samples in [tractor_beam(RATE), seeker_whine(RATE)] {
            let jump = (samples[0] - samples[samples.len() - 1]).abs();
            let largest_step = samples.windows(2).map(|pair| (pair[1] - pair[0]).abs()).fold(0.0, f32::max);
            assert!(jump <= largest_step * 1.01, "seam {jump} vs step {largest_step}");
        }
    }
}
