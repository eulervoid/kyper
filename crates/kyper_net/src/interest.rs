//! Interest management (PLAN §2.3, §7): the server sends each client only the things
//! subject to the visibility rule (ships, mines, seekers, ...: everything `Observable`) that
//! the client's ships can perceive. Hidden ships are not sent, so a modified client has
//! nothing to show, and they cost no traffic. The exceptions are those that give themselves
//! away: by a light, a tractor beam or a sound (below).
//!
//! Perceive = the sim's `Sight` (§7.3), what the ships see and what they glimpse in the band
//! beyond their reach (which the client draws faintly), plus a margin, so things are sent a
//! little before they come into sight: everything within the sensor radius plus [`INTEREST_MARGIN`], and
//! anything still in sight [`LINGER_TICKS`] ago. Rocks, derelicts, substances, transports and fog
//! clouds are always visible and always sent, and so are ships in the arms of a transport and
//! the explosion of one shot down.
//!
//! Lights shine past what hides their owner: something whose light falls where one of the
//! client's ships sees it is sent, so the client can draw that light. It doesn't draw the
//! owner (§7.4).
//!
//! So do tractor beams: the holder of a beam that one of the client's ships has in view
//! (`Surroundings::beam_shows`) is sent, and what it holds, so the client can draw the beam.
//! It draws neither of the two (§7.4). A beam out of view is no reason to send its holder.
//!
//! A client's own probes and decoys are always sent: the player follows them wherever they
//! go.
//!
//! Shots and hits follow what they belong to: a shot is sent while its shooter is, a hit while
//! what it hit is. Otherwise shots would give a hidden ship away.
//!
//! Beams tie bodies together, and prediction needs both ends: whatever a perceived beam
//! holds and whatever holds a client's ship with a beam is perceived too.
//!
//! Hidden things can still be heard (§7.5): anything making a sound within its hearing
//! range of one of the client's ships is sent too. The client plays sounds from what it
//! predicts (a ship's engines, beam and shots) and draws only what its own ships see or
//! glimpse, so a hidden ship is heard but not shown. A modified client could show it, but the sound
//! already gives it away.

use avian2d::prelude::*;
use bevy::ecs::entity::{EntityHashMap, EntityHashSet};
use bevy::ecs::query::QueryData;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy_replicon::server::visibility::client_visibility::ClientVisibility;
use kyper_sim::beam::TractorBeam;
use kyper_sim::breakup::BREAKUP_HEARING_RANGE;
use kyper_sim::prelude::*;
use lightyear::prelude::input::native::NativeStateSequence;
use lightyear::prelude::server::input::InputRebroadcaster;
use lightyear::prelude::server::*;
use lightyear::prelude::*;

/// How far (m) past the sensor radius a client is sent things it can't see yet.
pub const INTEREST_MARGIN: f32 = 12.0;
/// How long (ticks) things stay sent after they were last perceived, so they don't despawn
/// and respawn on the client at the edge of sight.
pub const LINGER_TICKS: u64 = 64;
/// How often (ticks) each light and beam of something out of sight is checked for showing:
/// it takes many rays. Well within [`LINGER_TICKS`], so one that shows stays sent.
const SHOWING_CHECK_TICKS: u64 = 4;

/// How far (m) a hunting seeker's whine carries. The client's mix plays it this far; the
/// sim makes no noise of it, so it has no `NoiseKind`.
const SEEKER_HEARING_RANGE: f32 = 35.0;

pub(crate) fn plugin(app: &mut App) {
    app.add_observer(add_interest).add_systems(
        PostUpdate,
        (update_interest, rebroadcast_inputs_to_viewers)
            .chain()
            // A frame without a tick changes nothing in the world, and nothing is replicated in it.
            .run_if(resource_changed::<SimTick>)
            .before(ReplicationSystems::Send),
    );
}

/// What one client is sent of the entities subject to the visibility rule. On the server's
/// link to that client.
#[derive(Component, Default, Debug)]
pub struct Interest {
    /// Sent to the client, with the last tick one of its ships perceived them.
    shown: EntityHashMap<u64>,
    /// Hidden from the client.
    hidden: EntityHashSet,
    /// Shots and hits hidden from the client, because their shooter or target is.
    hidden_followers: EntityHashSet,
    pub stats: InterestStats,
}

impl Interest {
    pub fn shows(&self, entity: Entity) -> bool {
        self.shown.contains_key(&entity)
    }
}

/// How well the margin works: things that came into sight before they were sent can't be
/// on the client in time and pop in.
#[derive(Default, Clone, Copy, Debug)]
pub struct InterestStats {
    /// Sent while still out of sight (in the margin or on a beam).
    pub sent_early: u32,
    /// Sent only once in sight.
    pub popped_in: u32,
    /// Sent while out of sight because it was heard.
    pub heard: u32,
    /// Sent while out of sight because its light showed.
    pub lit: u32,
    /// Sent while out of sight because its tractor beam was in view.
    pub beaming: u32,
    /// Hidden again after lingering.
    pub hidden: u32,
}

/// Only connected links that replication goes to carry replicon's `ClientVisibility`; until
/// then, hiding an entity from them has no effect.
fn add_interest(
    trigger: On<Add<ClientVisibility>>,
    links: Query<(), With<ClientOf>>,
    mut commands: Commands,
) {
    if links.contains(trigger.entity) {
        commands.entity(trigger.entity).insert(Interest::default());
    }
}

/// Why a client perceives something.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Perceived {
    /// One of its ships sees or glimpses it (or it is one of its ships).
    InSight,
    /// Close enough that it may come into sight any moment, or tied to a perceived body
    /// by a beam.
    Nearby,
    /// Out of sight, but its light falls where one of the client's ships sees it.
    LightShows,
    /// Out of sight, but one of the client's ships has its tractor beam in view.
    BeamShows,
    /// Out of sight, but making a sound one of its ships hears.
    Audible,
}

/// What makes the sounds an observable can make.
#[derive(QueryData)]
struct Noise {
    position: &'static Position,
    beam: Option<&'static TractorBeam>,
    propulsion: Option<&'static Propulsion>,
    input: Option<&'static ShipInput>,
    seeker: Option<&'static Seeker>,
    sentry: Option<&'static Sentry>,
    clamp: Option<&'static Clamp>,
    item_use: Option<&'static ItemUse>,
    machine: Option<&'static Machine>,
    synthesizer: Option<&'static Synthesizer>,
    scout: Option<&'static GuardScout>,
    explosion: Has<Explosion>,
    breakup: Option<&'static Breakup>,
    inactive: Option<&'static ShipInactive>,
}

impl NoiseItem<'_, '_> {
    /// How far the loudest sound it makes right now carries, if it makes any.
    fn hearing_range(&self) -> Option<f32> {
        if self.inactive.is_some() {
            return None;
        }
        let engine = self
            .propulsion
            .is_some_and(|propulsion| propulsion.linear != Vec2::ZERO || propulsion.angular != 0.0)
            .then_some(NoiseKind::Engine.hearing_range());
        let beam = matches!(
            self.beam,
            Some(TractorBeam::Searching { .. } | TractorBeam::Attached { .. })
        )
        .then_some(NoiseKind::TractorBeam.hearing_range());
        let seeker =
            matches!(self.seeker, Some(Seeker::Hunting { .. })).then_some(SEEKER_HEARING_RANGE);
        let ship_shots = self
            .input
            .is_some_and(|input| input.fire)
            .then_some(NoiseKind::Shot.hearing_range());
        let sentry_shots = matches!(
            self.sentry,
            Some(Sentry {
                mode: SentryMode::Tracking { .. },
                ..
            })
        )
        .then_some(NoiseKind::Shot.hearing_range());
        let drilling = self
            .clamp
            .is_some_and(|clamp| clamp.drill() != Drill::Idle)
            .then_some(NoiseKind::Drill.hearing_range());
        let machine = self
            .machine
            .and_then(|machine| machine.noise(self.synthesizer))
            .map(NoiseKind::hearing_range);
        let signal = self
            .scout
            .and_then(GuardScout::signalling)
            .map(|_| NoiseKind::GuardSignal.hearing_range());
        let gathering_space = self
            .item_use
            .is_some_and(ItemUse::gathers_space)
            .then_some(NoiseKind::GatheringSpace.hearing_range());
        let explosion = self
            .explosion
            .then_some(NoiseKind::Explosion.hearing_range());
        let breakup = self.breakup.map(|_| BREAKUP_HEARING_RANGE);
        [
            engine,
            beam,
            seeker,
            ship_shots,
            sentry_shots,
            drilling,
            machine,
            signal,
            gathering_space,
            explosion,
            breakup,
        ]
        .into_iter()
        .flatten()
        .reduce(f32::max)
    }
}

/// Whether the light or beam of `entity` is checked for showing in a frame whose last tick is
/// `tick`, the last of `ticks_passed` since the previous check. They take turns, so each tick
/// checks a share of them.
fn showing_check_due(entity: Entity, tick: u64, ticks_passed: u64) -> bool {
    (tick + u64::from(entity.index_u32())) % SHOWING_CHECK_TICKS < ticks_passed
}

/// One of the client's own ships, as far as it matters for what the client perceives.
struct OwnShip<'a> {
    entity: Entity,
    position: Vec2,
    sight: &'a Sight,
    /// How far it sees lights and beams (m).
    optics_range: f32,
}

impl OwnShip<'_> {
    /// The ship and what it sees or glimpses. Ships deeper in shadow or fog than the glimpse band
    /// are in neither list, so they stay unsent.
    fn in_sight(&self) -> impl Iterator<Item = Entity> + '_ {
        std::iter::once(self.entity)
            .chain(self.sight.visible.iter().copied())
            .chain(self.sight.glimpsed.iter().map(|glimpse| glimpse.entity))
    }
}

/// What a client can perceive of the world with its ships.
#[derive(SystemParam)]
struct Perceivable<'w, 's> {
    light_config: Res<'w, LightConfig>,
    beam_config: Res<'w, BeamConfig>,
    surroundings: Surroundings<'w, 's>,
    observables: Query<'w, 's, (Entity, Noise), (With<Observable>, With<Replicate>)>,
    // Not mines: the client draws their warning light itself, with the mine.
    lights: Query<
        'w,
        's,
        (Entity, &'static Position, &'static LightSource),
        (With<Observable>, With<Replicate>, Without<Mine>),
    >,
    bodies: Query<'w, 's, (&'static Position, &'static Rotation)>,
    probes: Query<'w, 's, (Entity, &'static Probe), With<Replicate>>,
    decoys: Query<'w, 's, (Entity, &'static Decoy), With<Replicate>>,
    tugs: Query<'w, 's, (Entity, &'static Tug), With<Replicate>>,
}

impl Perceivable<'_, '_> {
    /// What `ships` perceive, and why. Lights and beams are only checked for showing if
    /// `check_due` says so for their entity.
    fn perceived_by(
        &self,
        ships: &[OwnShip],
        check_due: impl Fn(Entity) -> bool,
    ) -> EntityHashMap<Perceived> {
        let mut perceived: EntityHashMap<Perceived> = ships
            .iter()
            .flat_map(OwnShip::in_sight)
            .map(|entity| (entity, Perceived::InSight))
            .collect();
        self.add_nearby_and_audible(ships, &mut perceived);
        // These take many rays, so only for what isn't perceived anyway.
        self.add_showing_lights(ships, &check_due, &mut perceived);
        self.add_showing_beams(ships, &check_due, &mut perceived);
        self.add_own_devices(ships, &mut perceived);
        // Last: beams on ships the client doesn't perceive don't matter.
        self.add_held(&mut perceived);
        perceived
    }

    fn add_nearby_and_audible(&self, ships: &[OwnShip], perceived: &mut EntityHashMap<Perceived>) {
        let reveal_radius = self.light_config.sensor_radius + INTEREST_MARGIN;
        for (entity, noise) in &self.observables {
            let distance = ships
                .iter()
                .map(|ship| ship.position.distance(noise.position.0))
                .fold(f32::INFINITY, f32::min);
            let holds_own_ship = beam_target(noise.beam)
                .is_some_and(|target| ships.iter().any(|ship| ship.entity == target));
            // In the arms of its transport, which everyone sees.
            let is_aboard = noise.inactive == Some(&ShipInactive::Aboard);
            // A transport's end shows wherever the transport did.
            let is_transport_end = noise
                .breakup
                .is_some_and(|breakup| breakup.of == Breakable::Transport);
            if distance <= reveal_radius || holds_own_ship || is_aboard || is_transport_end {
                perceived.entry(entity).or_insert(Perceived::Nearby);
            } else if noise.hearing_range().is_some_and(|range| distance <= range) {
                perceived.entry(entity).or_insert(Perceived::Audible);
            }
        }
    }

    fn add_showing_lights(
        &self,
        ships: &[OwnShip],
        check_due: impl Fn(Entity) -> bool,
        perceived: &mut EntityHashMap<Perceived>,
    ) {
        for (entity, position, light) in &self.lights {
            if check_due(entity)
                && !perceived.contains_key(&entity)
                && ships.iter().any(|ship| {
                    self.surroundings.light_shows(
                        light,
                        position.0,
                        ship.position,
                        ship.optics_range,
                    )
                })
            {
                perceived.insert(entity, Perceived::LightShows);
            }
        }
    }

    fn add_showing_beams(
        &self,
        ships: &[OwnShip],
        check_due: impl Fn(Entity) -> bool,
        perceived: &mut EntityHashMap<Perceived>,
    ) {
        for (entity, noise) in &self.observables {
            if !check_due(entity) || perceived.contains_key(&entity) {
                continue;
            }
            let holder = noise.position.0;
            let Some(end) = noise
                .beam
                .and_then(|beam| beam.end(holder, self.beam_config.range, &self.bodies))
            else {
                continue;
            };
            if ships.iter().any(|ship| {
                self.surroundings
                    .beam_shows(holder, end, ship.position, ship.optics_range)
            }) {
                perceived.insert(entity, Perceived::BeamShows);
            }
        }
    }

    /// The probes, decoys and collector drones of `ships`, wherever they are.
    fn add_own_devices(&self, ships: &[OwnShip], perceived: &mut EntityHashMap<Perceived>) {
        let probes = self
            .probes
            .iter()
            .map(|(probe, &Probe { owner, .. })| (probe, owner));
        let decoys = self
            .decoys
            .iter()
            .map(|(decoy, &Decoy { owner, .. })| (decoy, owner));
        let collectors = self
            .tugs
            .iter()
            .filter(|(_, tug)| tug.is_collector_of(tug.home))
            .map(|(drone, tug)| (drone, tug.home));
        for (device, owner) in probes.chain(decoys).chain(collectors) {
            if ships.iter().any(|ship| ship.entity == owner) {
                perceived.insert(device, Perceived::InSight);
            }
        }
    }

    /// What perceived beams hold.
    fn add_held(&self, perceived: &mut EntityHashMap<Perceived>) {
        let held: Vec<Entity> = perceived
            .keys()
            .filter_map(|&entity| beam_target(self.observables.get(entity).ok()?.1.beam))
            .collect();
        for target in held {
            perceived.entry(target).or_insert(Perceived::Nearby);
        }
    }
}

fn update_interest(
    tick: Res<SimTick>,
    mut last_tick: Local<u64>,
    mut links: Query<(Entity, &mut Interest), With<ClientVisibility>>,
    own_ships: Query<(Entity, &ControlledBy, &Position, &Sight, &Optics), With<Ship>>,
    perceivable: Perceivable,
    shots: Query<(Entity, &Projectile), With<Replicate>>,
    hits: Query<(Entity, &ProjectileHit), With<Replicate>>,
    mut commands: Commands,
) {
    // A slow frame holds several ticks.
    let ticks_passed = tick.0.saturating_sub(*last_tick);
    *last_tick = tick.0;
    let check_due = |entity: Entity| showing_check_due(entity, tick.0, ticks_passed);
    for (link, mut interest) in &mut links {
        let ships: Vec<OwnShip> = own_ships
            .iter()
            .filter(|(_, controlled_by, ..)| controlled_by.owner == link)
            .map(|(entity, _, position, sight, optics)| OwnShip {
                entity,
                position: position.0,
                sight,
                optics_range: optics.range,
            })
            .collect();
        let perceived = perceivable.perceived_by(&ships, check_due);

        let interest = &mut *interest;
        // Forget despawned entities.
        interest
            .shown
            .retain(|entity, _| perceivable.observables.contains(*entity));
        interest
            .hidden
            .retain(|entity| perceivable.observables.contains(*entity));
        for (entity, ..) in &perceivable.observables {
            match perceived.get(&entity) {
                Some(&reason) => {
                    // New entities start visible; hidden ones have to be shown.
                    if interest.hidden.remove(&entity) {
                        commands.gain_visibility(entity, link);
                        match reason {
                            Perceived::InSight => interest.stats.popped_in += 1,
                            Perceived::Nearby => interest.stats.sent_early += 1,
                            Perceived::LightShows => interest.stats.lit += 1,
                            Perceived::BeamShows => interest.stats.beaming += 1,
                            Perceived::Audible => interest.stats.heard += 1,
                        }
                    }
                    interest.shown.insert(entity, tick.0);
                }
                None => match interest.shown.get(&entity) {
                    Some(&last_perceived)
                        if tick.0.saturating_sub(last_perceived) <= LINGER_TICKS => {}
                    Some(_) => {
                        interest.shown.remove(&entity);
                        interest.hidden.insert(entity);
                        commands.lose_visibility(entity, link);
                        interest.stats.hidden += 1;
                    }
                    None => {
                        if interest.hidden.insert(entity) {
                            commands.lose_visibility(entity, link);
                        }
                    }
                },
            }
        }

        interest
            .hidden_followers
            .retain(|entity| shots.contains(*entity) || hits.contains(*entity));
        let followers = shots
            .iter()
            .map(|(shot, projectile)| (shot, projectile.shooter))
            .chain(
                hits.iter()
                    .map(|(hit, projectile_hit)| (hit, projectile_hit.target)),
            );
        for (follower, leader) in followers {
            if interest.hidden.contains(&leader) {
                if interest.hidden_followers.insert(follower) {
                    commands.lose_visibility(follower, link);
                }
            } else if interest.hidden_followers.remove(&follower) {
                commands.gain_visibility(follower, link);
            }
        }
    }
}

fn beam_target(beam: Option<&TractorBeam>) -> Option<Entity> {
    match beam? {
        TractorBeam::Attached { target, .. } => Some(*target),
        TractorBeam::Idle | TractorBeam::Searching { .. } | TractorBeam::Broken => None,
    }
}

type ShipInputRebroadcaster = InputRebroadcaster<NativeStateSequence<ShipInput>>;

/// The server passes each client's inputs on to the others so they can predict its ship;
/// only to those that are sent the ship.
fn rebroadcast_inputs_to_viewers(
    links: Query<(
        Entity,
        &RemoteId,
        &Interest,
        Option<&ShipInputRebroadcaster>,
    )>,
    own_ships: Query<(Entity, &ControlledBy), With<Ship>>,
    mut commands: Commands,
) {
    for (link, _, _, rebroadcaster) in &links {
        let ships: Vec<Entity> = own_ships
            .iter()
            .filter(|(_, controlled_by)| controlled_by.owner == link)
            .map(|(ship, _)| ship)
            .collect();
        let mut viewers: Vec<PeerId> = links
            .iter()
            .filter(|(viewer, _, interest, _)| {
                *viewer != link && ships.iter().any(|&ship| interest.shows(ship))
            })
            .map(|(_, remote, ..)| remote.0)
            .collect();
        viewers.sort();
        let target = NetworkTarget::Only(viewers.into_iter().collect());
        let unchanged = matches!(rebroadcaster, Some(InputRebroadcaster::Target(current)) if *current == target);
        if !unchanged {
            commands
                .entity(link)
                .insert(ShipInputRebroadcaster::Target(target));
        }
    }
}

#[cfg(test)]
mod tests {
    use kyper_sim::breakup::BREAKUP_TICKS;
    use kyper_sim::health::{Damage, DamageKind, HitArea};
    use kyper_sim::transport::{Course, Transport, TransportState, transport_bundle};

    use super::*;
    use crate::server::player_ship;
    use crate::test_session::Session;

    #[test]
    fn a_ship_that_gathers_space_is_heard_from_afar() {
        let mut world = World::new();
        let ship = world.spawn((Position(Vec2::ZERO), ItemUse::default())).id();
        let mut noises = world.query::<Noise>();
        let mut hearing_range = |world: &mut World, item_use| {
            world.entity_mut(ship).insert(item_use);
            noises.get(world, ship).unwrap().hearing_range()
        };
        let using = |kind| ItemUse::Using { kind, done_tick: 1 };
        assert_eq!(hearing_range(&mut world, ItemUse::Idle), None);
        assert_eq!(hearing_range(&mut world, using(ItemKind::RepairKit)), None);
        assert_eq!(
            hearing_range(&mut world, using(ItemKind::WarpBeacon)),
            Some(NoiseKind::GatheringSpace.hearing_range())
        );
    }

    /// However many ticks the frames hold, each entity is checked once in every
    /// [`SHOWING_CHECK_TICKS`], or in every frame if that holds more.
    #[test]
    fn slow_frames_skip_no_check() {
        let mut world = World::new();
        let entities = [(); 8].map(|_| world.spawn_empty().id());
        for ticks_per_frame in 1..=6 {
            for entity in entities {
                let checks = (1..=SHOWING_CHECK_TICKS)
                    .filter(|frame| {
                        showing_check_due(entity, 100 + frame * ticks_per_frame, ticks_per_frame)
                    })
                    .count() as u64;
                assert_eq!(checks, ticks_per_frame.min(SHOWING_CHECK_TICKS));
            }
        }
    }

    #[test]
    fn glimpsed_ships_are_sent_and_deeper_ones_not() {
        let mut world = World::new();
        let [own, seen, glimpsed, deep] = [(); 4].map(|_| world.spawn_empty().id());
        let sight = Sight {
            visible: vec![seen],
            glimpsed: vec![Glimpse {
                entity: glimpsed,
                clarity: 0.3,
            }],
            contacts: Vec::new(),
            tracks: Vec::new(),
        };
        let ship = OwnShip {
            entity: own,
            position: Vec2::ZERO,
            sight: &sight,
            optics_range: 0.0,
        };
        let sent: Vec<Entity> = ship.in_sight().collect();
        assert_eq!(sent, [own, seen, glimpsed]);
        assert!(!sent.contains(&deep), "beyond the band");
    }

    /// A client that comes near where a ship died long before is sent it destroyed, as if that had
    /// just happened: only `at_tick` tells it from a fresh end.
    #[test]
    fn a_ship_destroyed_out_of_perception_arrives_with_the_tick_of_its_end() {
        /// The ends that arrived: their tick, and the client's when they did.
        #[derive(Resource, Default)]
        struct ArrivedEnds(Vec<(u64, u64)>);

        let mut session = Session::start_match(1);
        let link = session.clients[0].1;
        session.clients[0]
            .0
            .init_resource::<ArrivedEnds>()
            .add_observer(
                |add: On<Add<ShipInactive>>,
                 tick: Res<SimTick>,
                 ships: Query<&ShipInactive>,
                 mut arrived: ResMut<ArrivedEnds>| {
                    if let Ok(&ShipInactive::Destroyed { at_tick, .. }) = ships.get(add.entity) {
                        arrived.0.push((at_tick, tick.0));
                    }
                },
            );
        let world = session.server.world_mut();
        let ship_config = world.resource::<ShipConfig>().clone();
        let [own, doomed] = [Vec2::ZERO, Vec2::new(0.0, 300.0)]
            .map(|place| spawn_ship(&mut world.commands(), &ship_config, place));
        world.flush();
        world
            .entity_mut(own)
            .insert(player_ship(link, PeerId::Entity(1)));
        world.get_mut::<Shield>(doomed).unwrap().charge = 0.0;
        world.write_message(Damage {
            target: doomed,
            amount: 1e6,
            point: Vec2::new(0.0, 300.0),
            direction: Vec2::X,
            area: HitArea::Point,
            source: None,
            kind: DamageKind::Force,
        });
        for _ in 0..2 * LINGER_TICKS {
            session.tick();
        }
        let Some(&ShipInactive::Destroyed { at_tick, .. }) =
            session.server.world().get::<ShipInactive>(doomed)
        else {
            panic!("the ship is destroyed");
        };
        let arrived = |clients: &[(App, Entity)]| {
            let ends = clients[0].0.world().resource::<ArrivedEnds>();
            ends.0.clone()
        };
        assert_eq!(arrived(&session.clients), [], "out of perception");

        let world = session.server.world_mut();
        world.get_mut::<Position>(own).unwrap().0 = Vec2::new(0.0, 290.0);
        session.tick_until("the destroyed ship", |_, clients| {
            !arrived(clients).is_empty()
        });
        let ends = arrived(&session.clients);
        let [(arrived_at_tick, client_tick)] = ends[..] else {
            panic!("one end, not {ends:?}");
        };
        assert_eq!(arrived_at_tick, at_tick);
        assert!(client_tick - at_tick >= LINGER_TICKS);
    }

    /// A transport shot down explodes for everyone: for the caller aboard, whose ship sees nothing
    /// any more, and for a player far out of its perception. Neither gets the ship's own explosion
    /// on top, which the client shows when a ship becomes inactive by being destroyed.
    #[test]
    fn a_transport_shot_down_ends_once_on_every_client() {
        #[derive(Resource, Default)]
        struct ShownEnds {
            ships: usize,
            transports: usize,
        }

        for aboard in [false, true] {
            let mut session = Session::start_match(2);
            for (client, _) in &mut session.clients {
                client
                    .init_resource::<ShownEnds>()
                    .add_observer(
                        |add: On<Add<ShipInactive>>,
                         ships: Query<&ShipInactive>,
                         mut shown: ResMut<ShownEnds>| {
                            if let Ok(ShipInactive::Destroyed { .. }) = ships.get(add.entity) {
                                shown.ships += 1;
                            }
                        },
                    )
                    .add_observer(
                        |add: On<Add<Breakup>>,
                         breakups: Query<&Breakup>,
                         mut shown: ResMut<ShownEnds>| {
                            let breakup = breakups.get(add.entity).unwrap();
                            shown.transports += usize::from(breakup.of == Breakable::Transport);
                        },
                    );
            }
            let links = [session.clients[0].1, session.clients[1].1];
            let world = session.server.world_mut();
            let ship_config = world.resource::<ShipConfig>().clone();
            let [caller, _far] = [
                (links[0], 1, Vec2::new(0.0, -15.0)),
                (links[1], 2, Vec2::new(0.0, 300.0)),
            ]
            .map(|(link, number, place)| {
                let ship = spawn_ship(&mut world.commands(), &ship_config, place);
                world.flush();
                world
                    .entity_mut(ship)
                    .insert(player_ship(link, PeerId::Entity(number)));
                ship
            });
            let config = world.resource::<TransportConfig>().clone();
            let state = if aboard {
                world.entity_mut(caller).insert(ShipInactive::Aboard);
                TransportState::Departing {
                    course: Course::Holding,
                }
            } else {
                TransportState::Waiting {
                    departs_tick: u64::MAX,
                }
            };
            let transport = world
                .spawn(transport_bundle(
                    &config,
                    caller,
                    Vec2::ZERO,
                    Vec2::Y,
                    state,
                ))
                .id();
            session.tick_until("the transport", |_, clients| {
                clients.iter_mut().all(|(client, _)| {
                    let world = client.world_mut();
                    let transports = world.query::<&Transport>().iter(world).len();
                    let boarded = world
                        .query::<&ShipInactive>()
                        .iter(world)
                        .filter(|&&inactive| inactive == ShipInactive::Aboard)
                        .count();
                    transports == 1 && boarded == usize::from(aboard)
                })
            });

            let world = session.server.world_mut();
            world.get_mut::<Shield>(transport).unwrap().charge = 0.0;
            world.write_message(Damage {
                target: transport,
                amount: 1e6,
                point: Vec2::ZERO,
                direction: Vec2::X,
                area: HitArea::Point,
                source: None,
                kind: DamageKind::Force,
            });
            // Long enough for all of it to arrive, and to be gone again.
            for _ in 0..2 * BREAKUP_TICKS {
                session.tick();
            }
            assert!(session.server.world().get_entity(transport).is_err());
            let is_destroyed = matches!(
                session.server.world().get::<ShipInactive>(caller),
                Some(ShipInactive::Destroyed { .. })
            );
            assert_eq!(is_destroyed, aboard);
            for (client, _) in &session.clients {
                let shown = client.world().resource::<ShownEnds>();
                assert_eq!((shown.transports, shown.ships), (1, 0), "aboard: {aboard}");
            }
        }
    }
}
