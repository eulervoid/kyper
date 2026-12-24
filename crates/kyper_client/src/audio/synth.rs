//! The sampled loops, synthesized at startup from sines and envelopes. Each function
//! returns mono samples at `rate` Hz.
//!
//! Loops repeat seamlessly: their tones fit a whole number of cycles into the loop.

use std::f32::consts::TAU;

/// Peak level every sound is normalized to; the mix sets loudness per sound.
const PEAK: f32 = 0.8;

/// Tractor beam: two sines a hertz apart beating against each other, plus an octave. 1 s loop.
pub fn tractor_beam(rate: u32) -> Vec<f32> {
    let frames = rate as usize;
    let samples = (0..frames)
        .map(|frame| {
            let time = frame as f32 / rate as f32;
            (TAU * 220.0 * time).sin()
                + (TAU * 221.0 * time).sin()
                + 0.4 * (TAU * 440.0 * time).sin()
        })
        .collect();
    normalized(samples)
}

/// Mining laser: a buzzing hum (a soft square wave at 110 Hz) under a thin, pulsing
/// sizzle. 1 s loop; every frequency is a whole number of hertz, so it loops seamlessly.
pub fn mining_laser(rate: u32) -> Vec<f32> {
    let frames = rate as usize;
    let samples = (0..frames)
        .map(|frame| {
            let time = frame as f32 / rate as f32;
            let hum: f32 = [1.0f32, 3.0, 5.0, 7.0, 9.0]
                .iter()
                .map(|harmonic| (TAU * 110.0 * harmonic * time).sin() / harmonic)
                .sum();
            let pulse = 0.5 + 0.5 * (TAU * 12.0 * time).cos();
            hum + 0.25 * pulse * (TAU * 1650.0 * time).sin()
        })
        .collect();
    normalized(samples)
}

/// Drill: a motor's low growl (a soft sawtooth at 60 Hz) under rock grinding, a rough
/// noise that swells with each turn of the bit (6 a second). 1 s loop; the noise repeats
/// with the loop.
pub fn drill(rate: u32) -> Vec<f32> {
    let frames = rate as usize;
    let mut state = 0x2545_f491u32;
    let mut smoothed = 0.0f32;
    let samples = (0..frames)
        .map(|frame| {
            let time = frame as f32 / rate as f32;
            let growl: f32 = (1..=6)
                .map(|harmonic| (TAU * 60.0 * harmonic as f32 * time).sin() / harmonic as f32)
                .sum();
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            let white = state as f32 / u32::MAX as f32 * 2.0 - 1.0;
            // Low-passed: grinding, not hiss.
            smoothed += (white - smoothed) * 0.15;
            let turn = 0.55 + 0.45 * (TAU * 6.0 * time).cos();
            0.6 * growl + 1.6 * turn * smoothed
        })
        .collect();
    normalized(samples)
}

/// Canister depot: two small electric motors a little out of tune (90 and 93 Hz), and the
/// clicking of their ratchets (8 a second). 1 s loop.
pub fn winches(rate: u32) -> Vec<f32> {
    let frames = rate as usize;
    let samples = (0..frames)
        .map(|frame| {
            let time = frame as f32 / rate as f32;
            let motor = |frequency: f32| -> f32 {
                [1.0, 3.0, 5.0]
                    .iter()
                    .map(|harmonic| (TAU * frequency * harmonic * time).sin() / harmonic)
                    .sum()
            };
            let since_click = (time * 8.0).fract() / 8.0;
            let click = (-since_click * 180.0).exp() * (TAU * 1400.0 * time).sin();
            0.5 * (motor(90.0) + motor(93.0)) + 0.6 * click
        })
        .collect();
    normalized(samples)
}

/// Synthesizer: a reactor's hum, two low fifths (55 and 82 Hz) that swell twice a second, a hard
/// buzz of coils (220 Hz) on top, and its rotor's beat (4 a second). 1 s loop.
pub fn synthesis(rate: u32) -> Vec<f32> {
    let frames = rate as usize;
    let samples = (0..frames)
        .map(|frame| {
            let time = frame as f32 / rate as f32;
            let tone = |frequency: f32| (TAU * frequency * time).sin();
            let swell = 0.75 + 0.25 * (TAU * 2.0 * time).cos();
            let hum = tone(55.0) + 0.7 * tone(82.0) + 0.4 * tone(110.0);
            let coils = (3.0 * tone(220.0)).tanh();
            let beat = 0.6 + 0.4 * (TAU * 4.0 * time).cos();
            swell * hum + 0.22 * beat * coils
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

fn normalized(mut samples: Vec<f32>) -> Vec<f32> {
    let peak = samples
        .iter()
        .fold(0.0f32, |peak, sample| peak.max(sample.abs()));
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
        for samples in [
            tractor_beam(RATE),
            mining_laser(RATE),
            seeker_whine(RATE),
            drill(RATE),
            winches(RATE),
            synthesis(RATE),
        ] {
            assert!(samples.iter().all(|sample| sample.is_finite()));
            let peak = samples
                .iter()
                .fold(0.0f32, |peak, sample| peak.max(sample.abs()));
            assert!((peak - PEAK).abs() < 1e-4, "peak {peak}");
        }
    }

    #[test]
    fn loops_have_no_seam() {
        for samples in [
            tractor_beam(RATE),
            mining_laser(RATE),
            seeker_whine(RATE),
            drill(RATE),
            synthesis(RATE),
        ] {
            let jump = (samples[0] - samples[samples.len() - 1]).abs();
            let largest_step = samples
                .windows(2)
                .map(|pair| (pair[1] - pair[0]).abs())
                .fold(0.0, f32::max);
            assert!(
                jump <= largest_step * 1.01,
                "seam {jump} vs step {largest_step}"
            );
        }
    }
}
