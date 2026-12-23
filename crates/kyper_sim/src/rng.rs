use bevy::prelude::*;
use rand::SeedableRng;
use rand_chacha::ChaCha8Rng;

/// The simulation's only source of randomness. Seeded per match so the same seed
/// produces the same world.
///
/// Only the authoritative instance has one (inserted when a match starts). A rollback
/// doesn't restore it, so a predicted system that drew from it would come out differently
/// on every resimulation; on a client such a system fails for the missing resource instead.
/// Random decisions are the server's, and clients see their outcome through replication. A
/// predicted system that needs randomness would derive it from replicated state and the
/// tick instead.
///
/// A query's order is no spawn order, and differs between runs of the same seed: entities
/// come grouped by archetype, the groups in an order that shifts with whatever else the app
/// has spawned. So sort what a query gives by something of the world, like its position,
/// before picking from it at random.
#[derive(Resource, Deref, DerefMut)]
pub struct SimRng(pub ChaCha8Rng);

impl SimRng {
    pub fn from_seed(seed: u64) -> Self {
        Self(ChaCha8Rng::seed_from_u64(seed))
    }
}
