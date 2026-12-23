# /// script
# requires-python = ">=3.11"
# dependencies = ["numpy"]
# ///
"""Synthesizes the one-shots in assets/sounds/kyper: the warp's and the docking arms'.

Run with `uv run tools/sound/one_shots.py` from the repository's root; needs ffmpeg.
"""

import subprocess
from pathlib import Path

import numpy as np

RATE = 44_100
TARGET = Path("crates/kyper_client/assets/sounds/kyper")
random = np.random.default_rng(7)


def seconds(length: float) -> np.ndarray:
    return np.arange(int(length * RATE)) / RATE


def noise(length: float, low: float, high: float) -> np.ndarray:
    """Noise between two frequencies (Hz), at about full scale."""
    count = int(length * RATE)
    spectrum = np.fft.rfft(random.standard_normal(count))
    frequencies = np.fft.rfftfreq(count, 1 / RATE)
    # Soft edges, half an octave wide.
    octaves = np.log2(np.maximum(frequencies, 1.0))
    rise = np.clip((octaves - np.log2(low)) * 2 + 1, 0, 1)
    fall = np.clip((np.log2(high) - octaves) * 2 + 1, 0, 1)
    band = np.fft.irfft(spectrum * rise * fall, count)
    return band / (3 * band.std())


def sweep(frequency: np.ndarray) -> np.ndarray:
    """A sine that follows `frequency` (Hz)."""
    return np.sin(2 * np.pi * np.cumsum(frequency) / RATE)


def echoes(sound: np.ndarray, length: float, decay: float, level: float) -> np.ndarray:
    """A diffuse tail behind the sound, `length` (s) longer."""
    tail_time = seconds(length)
    impulse = noise(length, 80, 5000) * np.exp(-tail_time / decay)
    size = len(sound) + len(impulse)
    tail = np.fft.irfft(np.fft.rfft(sound, size) * np.fft.rfft(impulse, size), size)
    tail *= np.abs(sound).max() / np.abs(tail).max()
    return np.pad(sound, (0, size - len(sound))) + level * tail


def warp_gather() -> np.ndarray:
    """Space gathering: a drone and rushing air that rise and quicken for 3 s, then stop."""
    time = seconds(3.0)
    share = time / 3.0
    drone = sum(
        sweep(base * 2 ** (1.6 * share**2)) * level
        for base, level in [(48, 1.0), (72.4, 0.6), (97, 0.45), (193.5, 0.2)]
    )
    flutter = 0.5 + 0.5 * sweep(5 + 26 * share**2)
    air = sum(
        noise(3.0, low, low * 2) * np.clip(1 - np.abs(share * 4.2 - index) / 1.5, 0, 1)
        for index, low in enumerate([180, 360, 720, 1440, 2880])
    )
    whine = sweep(420 * 2 ** (2.2 * share**2)) * share**3
    sound = drone * 0.35 + air * (0.4 + 0.6 * flutter) + whine * 0.16
    return sound * share**1.7 * np.clip((3.0 - time) / 0.03, 0, 1)


def warp_tear() -> np.ndarray:
    """Space tearing open: a crack, a deep drop, and arcs that sizzle out as it settles."""
    time = seconds(2.2)
    crack = noise(2.2, 400, 9000) * np.exp(-time / 0.045)
    drop = sweep(34 + 110 * np.exp(-time / 0.11)) * np.exp(-time / 0.55)
    rush = noise(2.2, 120, 1400) * np.exp(-time / 0.32)
    sparks = np.zeros_like(time)
    for start in np.sort(random.exponential(0.5, 70)):
        at = int(start * RATE)
        length = min(int(random.uniform(0.004, 0.03) * RATE), len(time) - at)
        if length > 0:
            sparks[at : at + length] += np.linspace(1, 0, length) ** 2 * random.uniform(0.3, 1)
    sizzle = noise(2.2, 1800, 8000) * sparks * np.exp(-time / 0.7)
    shimmer = sum(
        sweep(np.full_like(time, pitch) * (1 - 0.03 * time)) for pitch in (311, 467, 739)
    ) * np.exp(-time / 0.6) * (1 - np.exp(-time / 0.08))
    sound = crack * 0.9 + drop * 1.1 + rush * 0.8 + sizzle * 0.7 + shimmer * 0.05
    return echoes(sound, 1.4, 0.35, 0.3)


def arms_move() -> np.ndarray:
    """The docking arms' motors spinning up, running and stopping."""
    time = seconds(0.85)
    speed = np.clip(time / 0.16, 0, 1) * np.clip((0.85 - time) / 0.2, 0, 1)
    pitch = 90 + 150 * speed
    motor = sum(sweep(pitch * harmonic) / harmonic for harmonic in (1, 2, 3, 5, 8))
    gears = noise(0.85, 900, 3500) * (0.5 + 0.5 * sweep(pitch / 4))
    return (motor * 0.35 + gears * 0.5) * speed**0.7


def gas_hiss() -> np.ndarray:
    """Gas blown out of a valve."""
    time = seconds(0.9)
    body = noise(0.9, 1500, 9000) + 0.5 * noise(0.9, 300, 900) * np.exp(-time / 0.08)
    return body * np.clip(time / 0.012, 0, 1) * np.exp(-time / 0.24)


def save(name: str, sound: np.ndarray) -> None:
    # Fade the last bit out, and peak at -3 dB like the recordings.
    fade = np.clip(np.arange(len(sound))[::-1] / (0.02 * RATE), 0, 1)
    sound = sound * fade
    sound *= 10 ** (-3 / 20) / np.abs(sound).max()
    subprocess.run(
        ["ffmpeg", "-y", "-loglevel", "error", "-f", "f32le", "-ar", str(RATE), "-ac", "1"]
        + ["-i", "-", "-c:a", "libvorbis", "-q:a", "5", "-map_metadata", "-1"]
        + ["-fflags", "+bitexact", "-flags:a", "+bitexact", str(TARGET / f"{name}_000.ogg")],
        input=sound.astype("<f4").tobytes(),
        check=True,
    )


for make in (warp_gather, warp_tear, arms_move, gas_hiss):
    save(make.__name__, make())
