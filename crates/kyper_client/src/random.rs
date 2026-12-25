//! Small deterministic random numbers for decoration, which needs no seeded sim RNG.

/// Uniform random numbers in `0..1`, the same sequence for the same seed.
pub(crate) fn decoration_random(seed: u32) -> impl FnMut() -> f32 {
    // From 0, xorshift never gets anywhere.
    let mut state = seed.max(1);
    move || next_random(&mut state)
}

/// Moves `state`, which must not be 0, on (xorshift) and returns it as a number in `0..1`.
pub(crate) fn next_random(state: &mut u32) -> f32 {
    *state ^= *state << 13;
    *state ^= *state >> 17;
    *state ^= *state << 5;
    *state as f32 / u32::MAX as f32
}
