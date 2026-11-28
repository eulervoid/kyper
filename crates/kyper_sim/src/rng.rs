use bevy::prelude::*;
use rand::SeedableRng;
use rand_chacha::ChaCha8Rng;

/// The simulation's only source of randomness. Seeded per match so the same seed
/// produces the same world (needed for server/client consistency later).
#[derive(Resource, Deref, DerefMut)]
pub struct SimRng(pub ChaCha8Rng);

impl SimRng {
    pub fn from_seed(seed: u64) -> Self {
        Self(ChaCha8Rng::seed_from_u64(seed))
    }
}
