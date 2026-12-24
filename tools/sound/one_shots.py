# /// script
# requires-python = ">=3.11"
# dependencies = ["numpy"]
# ///
"""Synthesizes the one-shots in assets/sounds/kyper: the warp's, the docking arms',
the ion cannon's, the scanner bow's, the discoveries', the compressing rig's, the
station's and the synthesizer's.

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


def ion_shot() -> np.ndarray:
    """A coil letting go: a hollow tone that drops fast, ringing, with a crackle on top."""
    time = seconds(0.55)
    pitch = 170 + 1250 * np.exp(-time / 0.05)
    # Modulated by a tone of its own pitch's ratio: metallic, unlike the bolts' plain sweep.
    ring = np.sin(2 * np.pi * np.cumsum(pitch) / RATE + 2.6 * np.exp(-time / 0.14) * sweep(pitch * 1.41))
    thump = sweep(48 + 90 * np.exp(-time / 0.03)) * np.exp(-time / 0.09)
    crackle = noise(0.55, 2500, 9000) * np.exp(-time / 0.035)
    return echoes(ring * np.exp(-time / 0.13) * 0.7 + thump * 0.8 + crackle * 0.35, 0.25, 0.08, 0.2)


def engines_slowed() -> np.ndarray:
    """Engines losing their power: a motor that winds down to a flutter, arcs over it."""
    time = seconds(1.1)
    speed = np.exp(-time / 0.42)
    motor = sum(sweep((45 + 260 * speed) * harmonic) / harmonic for harmonic in (1, 2, 3, 5))
    flutter = 0.65 + 0.35 * sweep(9 + 22 * speed)
    arcs = noise(1.1, 1800, 7000) * (sweep(17 + 40 * speed) > 0.72) * np.exp(-time / 0.3)
    return (motor * 0.4 * flutter + arcs * 0.5) * np.exp(-time / 0.5) * np.clip(time / 0.006, 0, 1)


def blips(pitches: list[float]) -> np.ndarray:
    """Short, dry beeps of an instrument, one after the other."""
    time = seconds(0.09)
    envelope = np.clip(time / 0.004, 0, 1) * np.clip((0.09 - time) / 0.03, 0, 1)
    beeps = [(sweep(np.full_like(time, pitch)) + 0.25 * sweep(np.full_like(time, pitch * 3))) * envelope for pitch in pitches]
    return echoes(mix(0.12 * len(pitches), [(index * 0.11, 1.0, beep) for index, beep in enumerate(beeps)]), 0.15, 0.05, 0.12)


def scan_finished() -> np.ndarray:
    """Two blips up."""
    return blips([988, 1480])


def cargo_scanned() -> np.ndarray:
    """A warning: down, twice."""
    return blips([1245, 880, 1245, 880])


def bell(pitch: float, length: float, decay: float) -> np.ndarray:
    """A struck glass bar: a pure tone whose higher, inharmonic partials die out first."""
    time = seconds(length)
    partials = [(1.0, 1.0, 1.0), (2.003, 0.35, 0.7), (2.76, 0.3, 0.45), (5.4, 0.12, 0.2)]
    tone = sum(
        sweep(np.full_like(time, pitch * ratio)) * level * np.exp(-time / (decay * share))
        for ratio, level, share in partials
    )
    return tone * np.clip(time / 0.004, 0, 1)


def pad(pitches: list[float], length: float, rise: float) -> np.ndarray:
    """A soft chord that swells for `rise` (s) and dies away, each voice slightly detuned."""
    time = seconds(length)
    voices = sum(
        sweep(pitch * harmonic * detune * (1 + 0.002 * np.sin(2 * np.pi * 4.5 * time))) / harmonic**1.6
        for pitch in pitches
        for detune in (0.997, 1.003)
        for harmonic in (1, 2, 3)
    )
    envelope = np.clip(time / rise, 0, 1) ** 1.5 * np.exp(-np.maximum(time - rise, 0) / 0.5)
    return voices / len(pitches) * envelope


def mix(length: float, parts: list[tuple[float, float, np.ndarray]]) -> np.ndarray:
    """`parts`, each its start (s), its level and its sound, over each other."""
    total = np.zeros(int(length * RATE))
    for start, level, sound in parts:
        at = int(start * RATE)
        sound = sound[: len(total) - at]
        total[at : at + len(sound)] += level * sound
    return total


# The discoveries are in D: each class adds notes and voices to the one below it.
D4, A4, D5, E5, FIS5, A5, CIS6, D6, FIS6, A6 = (
    293.66, 440.0, 587.33, 659.26, 739.99, 880.0, 1108.73, 1174.66, 1479.98, 1760.0,
)


def discovery_rare() -> np.ndarray:
    """Two notes, a fifth up."""
    notes = [(0.0, 0.8, bell(D5, 0.8, 0.22)), (0.11, 1.0, bell(A5, 0.9, 0.3))]
    return echoes(mix(1.0, notes), 0.5, 0.15, 0.15)


def discovery_exotic() -> np.ndarray:
    """Four notes up a chord, over a pad that swells under them."""
    run = [(index * 0.1, 0.8, bell(pitch, 1.1, 0.35)) for index, pitch in enumerate([D5, FIS5, A5])]
    parts = run + [(0.32, 1.0, bell(CIS6, 1.3, 0.5)), (0.0, 0.5, pad([D4, A4], 1.7, 0.4))]
    return echoes(mix(1.7, parts), 0.9, 0.25, 0.25)


def discovery_legendary() -> np.ndarray:
    """A low swell, a run up two octaves that lands on a full chord, and glitter after it."""
    time = seconds(3.0)
    run = [(0.15 + index * 0.075, 0.6, bell(pitch, 1.0, 0.3)) for index, pitch in enumerate([D5, E5, FIS5, A5, CIS6])]
    landing = 0.55
    chord = [(landing, 0.7, bell(pitch, 2.2, 0.9)) for pitch in (D5, A5, D6, FIS6)]
    glitter = [
        (landing + 0.25 + index * 0.09, 0.22 * 0.88**index, bell(random.choice([D6, FIS6, A6, A6 * 2]), 0.7, 0.2))
        for index in range(14)
    ]
    swell = sweep(np.full_like(time, D4 / 4)) + 0.6 * sweep(np.full_like(time, D4 / 2))
    swell *= np.clip(time / landing, 0, 1) ** 2 * np.exp(-np.maximum(time - landing, 0) / 0.6)
    air = noise(3.0, 3000, 9000) * np.clip(time / landing, 0, 1) ** 3 * np.exp(-np.maximum(time - landing, 0) / 0.12)
    under = [(0.0, 0.7, swell), (0.0, 0.25, air), (landing - 0.25, 0.9, pad([D4, A4, D5, FIS5], 2.6, 0.3))]
    return echoes(mix(3.0, run + chord + glitter + under), 1.4, 0.4, 0.35)


def press_slam() -> np.ndarray:
    """A rig's press: its hydraulics strain for a moment, the jaws slam shut, and it vents."""
    time = seconds(1.2)
    slam = 0.18
    after = np.maximum(time - slam, 0)
    struck = time >= slam
    strain = noise(1.2, 200, 900) * np.clip(time / slam, 0, 1) ** 2 * ~struck
    thud = sweep(45 + 70 * np.exp(-after / 0.04)) * np.exp(-after / 0.16) * struck
    knock = noise(1.2, 150, 2500) * np.exp(-after / 0.025) * struck
    clang = sum(
        sweep(np.full_like(time, pitch)) * level * np.exp(-after / decay) * struck
        for pitch, level, decay in [(312, 0.3, 0.12), (507, 0.2, 0.09), (843, 0.12, 0.06)]
    )
    vent = noise(1.2, 2500, 9000) * np.clip((after - 0.12) / 0.05, 0, 1) * np.exp(-after / 0.25)
    return echoes(0.35 * strain + 1.0 * thud + 0.9 * knock + clang + 0.35 * vent, 0.6, 0.12, 0.2)


# The station prints what it makes for 0.7 s (`PRINT_SECS` in `station_tab.rs`), then it is done.
PRINTED = 0.7


def printing() -> np.ndarray:
    """A print head running back and forth over its work, faster and higher as it gets on."""
    time = seconds(PRINTED)
    share = time / PRINTED
    passes = 0.5 + 0.5 * sweep(9 + 7 * share)
    motor = sum(sweep((140 + 160 * share) * harmonic) / harmonic for harmonic in (1, 2, 3, 5))
    weld = noise(PRINTED, 2500, 9000) * (random.random(len(time)) > 0.6) * passes
    return (motor * 0.25 + weld * 0.6) * np.clip(time / 0.03, 0, 1) * np.clip((PRINTED - time) / 0.04, 0, 1)


def clank(length: float) -> np.ndarray:
    """Clamps letting go of something heavy."""
    time = seconds(length)
    ring = sum(sweep(np.full_like(time, pitch)) for pitch in (187, 431, 689)) * np.exp(-time / 0.07)
    return ring * 0.3 + sweep(50 + 80 * np.exp(-time / 0.03)) * np.exp(-time / 0.1) + noise(length, 900, 6000) * np.exp(-time / 0.02)


def station_made() -> np.ndarray:
    """Printed, let go, and a note that says it is done."""
    parts = [(0.0, 0.5, printing()), (PRINTED, 0.9, clank(0.4)), (PRINTED + 0.03, 0.6, bell(A5, 0.9, 0.3))]
    return echoes(mix(1.8, parts), 0.4, 0.12, 0.15)


def fabricator_raised() -> np.ndarray:
    """Heavy modules driven into place, locked, and powered up to a chord."""
    time = seconds(2.4)
    power = sweep(D4 / 4 * (0.5 + 0.5 * np.clip((time - PRINTED) / 0.8, 0, 1)))
    power *= np.clip((time - PRINTED) / 0.5, 0, 1) * np.exp(-np.maximum(time - 1.4, 0) / 0.4)
    locks = [(start, level, clank(0.5)) for start, level in [(0.28, 0.5), (PRINTED, 1.0), (PRINTED + 0.14, 0.7)]]
    parts = [(0.0, 0.5, arms_move()), (0.0, 0.6, power), (PRINTED + 0.1, 0.6, pad([D4, A4, D5], 1.6, 0.35))]
    return echoes(mix(2.4, parts + locks), 0.8, 0.25, 0.25)


def decoded(discovery: np.ndarray) -> np.ndarray:
    """Data read out in quick tones, then the sound of what it turned out to be."""
    tone = seconds(0.035)
    envelope = np.clip(tone / 0.003, 0, 1) * np.clip((0.035 - tone) / 0.01, 0, 1)
    pitches = random.choice([D5, FIS5, A5, D6, FIS6, A6], int(PRINTED / 0.04))
    read = [
        (index * 0.04, 0.3, sweep(np.full_like(tone, pitch)) * envelope)
        for index, pitch in enumerate(pitches)
    ]
    discovery = discovery / np.abs(discovery).max()
    return mix(PRINTED + len(discovery) / RATE, read + [(PRINTED, 1.0, discovery)])


def decoded_rare() -> np.ndarray:
    return decoded(discovery_rare())


def decoded_exotic() -> np.ndarray:
    return decoded(discovery_exotic())


def decoded_legendary() -> np.ndarray:
    return decoded(discovery_legendary())


def substance_fused() -> np.ndarray:
    """A synthesizer's core finishing a unit: a rising charge that snaps shut, and a glassy ring."""
    time = seconds(1.6)
    snap = 0.35
    after = np.maximum(time - snap, 0)
    struck = time >= snap
    charge = sweep(110 + 330 * (np.clip(time / snap, 0, 1) ** 2)) * np.clip(time / snap, 0, 1) ** 2 * ~struck
    thud = sweep(50 + 60 * np.exp(-after / 0.05)) * np.exp(-after / 0.2) * struck
    crack = noise(1.6, 1500, 8000) * np.exp(-after / 0.02) * struck
    glass = [(snap, 0.5, bell(pitch, 1.2, 0.5)) for pitch in (D5, A5, E5 * 2)]
    return echoes(mix(1.6, [(0.0, 0.5, charge), (0.0, 0.9, thud), (0.0, 0.4, crack), *glass]), 0.8, 0.2, 0.25)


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


for make in (
    warp_gather,
    warp_tear,
    arms_move,
    gas_hiss,
    discovery_rare,
    discovery_exotic,
    discovery_legendary,
    # New ones at the end: they share `random`, so the ones above stay as they are.
    ion_shot,
    engines_slowed,
    scan_finished,
    cargo_scanned,
    press_slam,
    station_made,
    fabricator_raised,
    decoded_rare,
    decoded_exotic,
    decoded_legendary,
    substance_fused,
):
    save(make.__name__, make())
