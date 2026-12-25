//! Network protocol: which components replicate/predict, and the input type.

use std::f32::consts::TAU;

use avian2d::prelude::*;
use bevy::prelude::*;
use kyper_profile::{FabricatorKind, FabricatorLevel, Profile};
use kyper_sim::clamp::Clamp;
use kyper_sim::guards::{GuardArrival, GuardProbe, GuardShip};
use kyper_sim::rig::Rig;
use kyper_sim::salvage::HatchContents;

use crate::contacts::{KnowledgeOwner, ServerContacts};
use crate::finds::ServerFinds;
use kyper_sim::transport::{Course, Transport, TransportState, WarpOut};
use kyper_sim::{
    beam::{BeamPull, TractorBeam},
    input::{PreviousShipInput, ShipInput},
    prelude::*,
    weapon::{Projectile, Weapons},
};
use lightyear::avian2d::types_2d::position_rotation;
use lightyear::interpolation::prelude::{
    AppInterpolationExt, InterpolationFns, InterpolationRegistrationExt,
};
use lightyear::prelude::input::InputConfig;
use lightyear::prelude::input::native::InputPlugin;
use lightyear::prelude::*;
use serde::{Deserialize, Serialize};

/// Which client owns a ship.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Reflect)]
pub struct PlayerId(pub PeerId);

/// Where the server's match is, on its session entity (spawned by
/// [`start_server`](crate::server::start_server) next to [`ServerSettings`] and [`ServerRoster`]).
/// Players who joined follow it: into the match, to its results and back to the lobby.
#[derive(Component, Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub enum ServerMatch {
    /// In the lobby, before the first match or after the server left the results.
    #[default]
    Idle,
    /// In the lobby, every player ready: the match starts in `seconds_left` (rounded up).
    Countdown {
        seconds_left: u32,
    },
    Running(RunningMatch),
    /// The match ended and the server shows its results.
    Over(MatchResults),
}

/// The settings of the server's next match. Only the server edits them. Players see them here:
/// their own `MatchSettings` stay as they are, for their local matches.
#[derive(Component, Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct ServerSettings(pub MatchSettings);

/// The ships of the server's next match, in roster order: players in the order they joined,
/// then AI. The server keeps it up to date.
#[derive(Component, Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct ServerRoster(pub Vec<ServerRosterSlot>);

/// One ship in [`ServerRoster`], as the server sees it.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServerRosterSlot {
    /// A player who joined the server.
    Remote {
        peer: PeerId,
        readiness: Readiness,
    },
    Ai,
}

/// Whether a player who joined a server wants the next match to start. Once every seated
/// player is ready, the server counts down and starts it.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Readiness {
    #[default]
    NotReady,
    Ready,
}

impl Readiness {
    pub fn toggled(self) -> Self {
        match self {
            Self::NotReady => Self::Ready,
            Self::Ready => Self::NotReady,
        }
    }
}

/// A player marks themselves ready or not ready, client to server, on [`LobbyChannel`].
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct SetReadiness(pub Readiness);

/// A player changes their profile on the server, client to server, on [`LobbyChannel`]. The
/// server checks it against the player's profile, saves the profile and sends it back
/// ([`OwnProfile`]).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum ProfileRequest {
    /// Pick the loadout for the next match; the server fits it to the stash and the item
    /// capacities (`Stash::fit`).
    SetLoadout(Box<Loadout>),
    /// Buy one thing for its price (`kyper_profile::price`), if it is for
    /// sale and the credits are enough.
    Buy(Thing),
    /// Sell up to `count` of a thing from the stash for half its price each
    /// (`kyper_profile::sell_price`), as far as it holds more of them than the loadout takes.
    Sell { thing: Thing, count: u32 },
    /// Make one damaged part of the stash whole for its cost (`kyper_profile::repair_cost`), if
    /// the credits are enough.
    Repair(DamagedPart),
    /// Make one thing at the station (`Profile::make`), if its blueprint is known, its fabricator
    /// good enough and its cost covered.
    Make(Thing),
    /// Build a fabricator (level one) or raise it to `level` (`Profile::raise_fabricator`), if
    /// that is its next level and the cost is covered. Names the level, so that asking twice
    /// doesn't raise it twice.
    RaiseFabricator {
        kind: FabricatorKind,
        level: FabricatorLevel,
    },
    /// Use up a data core of this class to learn a blueprint (`Profile::decode_data_core`), if
    /// there is one left to learn. Which one is up to the server.
    DecodeDataCore(Rarity),
    /// Paint the ship, for the matches to come. Always possible.
    SetShipColor(ShipColor),
}

impl ProfileRequest {
    /// Changes `profile` as asked, within what its stash and its station allow: on the server for a player who
    /// joined it, in the game itself for its local players.
    pub fn apply(self, profile: &mut Profile, hold_config: &HoldConfig, modules: &ModuleConfig) {
        match self {
            ProfileRequest::SetLoadout(loadout) => {
                profile.loadout = profile.stash.fit(&loadout, hold_config, modules);
            }
            ProfileRequest::Buy(thing) => {
                profile.stash.buy(thing);
            }
            ProfileRequest::Sell { thing, count } => {
                profile.sell(thing, count);
            }
            ProfileRequest::Repair(part) => {
                profile.stash.repair(part);
            }
            ProfileRequest::Make(thing) => {
                profile.make(thing);
            }
            ProfileRequest::RaiseFabricator { kind, level } => {
                profile.raise_fabricator(kind, level);
            }
            ProfileRequest::DecodeDataCore(rarity) => {
                profile.decode_data_core(rarity);
            }
            ProfileRequest::SetShipColor(color) => profile.ship_color = color,
        }
    }
}

/// A player's own profile, server to that player only, on [`LobbyChannel`]: once they join,
/// after each [`ProfileRequest`] and whenever a match takes their loadout or banks their haul.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct OwnProfile {
    pub profile: Profile,
    /// The name of the file on the server with the player's earlier profile, if that couldn't be
    /// read and this is a new one (`StoredProfile::unreadable_file`).
    pub unreadable_file: Option<String>,
}

/// Lobby messages: few, and each must arrive, in order.
pub struct LobbyChannel;

/// [`MachineAlarm`]s, server to the machine's owner only, during a match.
pub struct MachineAlarmChannel;

pub struct ProtocolPlugin;

/// Roll back on a different beam state/target or a noticeably different rope length;
/// tension is visual only.
fn beam_should_rollback(confirmed: &TractorBeam, predicted: &TractorBeam) -> bool {
    match (confirmed, predicted) {
        (
            TractorBeam::Attached {
                target: t1,
                pull: p1,
                local_anchor: a1,
                ..
            },
            TractorBeam::Attached {
                target: t2,
                pull: p2,
                local_anchor: a2,
                ..
            },
        ) => {
            let pull_differs = match (p1, p2) {
                (BeamPull::Rope { length: l1 }, BeamPull::Rope { length: l2 }) => {
                    (l1 - l2).abs() > 0.05
                }
                (BeamPull::TakeIn { .. }, BeamPull::TakeIn { .. }) => p1 != p2,
                (BeamPull::Dock, BeamPull::Dock) => false,
                (BeamPull::Rope { .. }, BeamPull::TakeIn { .. } | BeamPull::Dock)
                | (BeamPull::TakeIn { .. }, BeamPull::Rope { .. } | BeamPull::Dock)
                | (BeamPull::Dock, BeamPull::Rope { .. } | BeamPull::TakeIn { .. }) => true,
            };
            t1 != t2 || pull_differs || a1.distance(*a2) > 0.05
        }
        (TractorBeam::Searching { .. }, TractorBeam::Searching { .. }) => false,
        _ => std::mem::discriminant(confirmed) != std::mem::discriminant(predicted),
    }
}

/// Roll back on a different state, target or shot timing, or a noticeably different aim.
fn sentry_should_rollback(confirmed: &Sentry, predicted: &Sentry) -> bool {
    confirmed.mode != predicted.mode || (confirmed.aim - predicted.aim).abs() > 0.01
}

/// Roll back on any difference but a slightly different planned heading: both sides plan
/// from their own view of the drifting rocks.
fn transport_should_rollback(confirmed: &Transport, predicted: &Transport) -> bool {
    let split = |transport: &Transport| match transport.state {
        TransportState::Departing { course } => (
            TransportState::Departing {
                course: Course::Holding,
            },
            Some(course),
        ),
        TransportState::Hauling { course } => (
            TransportState::Hauling {
                course: Course::Holding,
            },
            Some(course),
        ),
        TransportState::LeavingEmpty { course } => (TransportState::leaving_empty(), Some(course)),
        state @ (TransportState::WarpingIn { .. }
        | TransportState::Aborted { .. }
        | TransportState::Waiting { .. }
        | TransportState::Docking { .. }
        | TransportState::Berthing { .. }) => (state, None),
    };
    let ((confirmed_state, confirmed_course), (predicted_state, predicted_course)) =
        (split(confirmed), split(predicted));
    let course_differs = match (confirmed_course, predicted_course) {
        (Some(Course::Heading(a)), Some(Course::Heading(b))) => a.angle_to(*b).abs() > 0.01,
        (a, b) => a != b,
    };
    confirmed.caller != predicted.caller
        || confirmed.beacon != predicted.beacon
        || confirmed_state != predicted_state
        || confirmed.containers != predicted.containers
        || course_differs
}

/// Roll back on a zone shot open, or a noticeably different damage to one.
fn hit_zones_should_rollback(confirmed: &HitZones, predicted: &HitZones) -> bool {
    confirmed.0.len() != predicted.0.len()
        || confirmed.0.iter().zip(&predicted.0).any(|(a, b)| {
            (a.health.current <= 0.0) != (b.health.current <= 0.0)
                || (a.health.current - b.health.current).abs() > 0.5
        })
}

/// Roll back on a part of a ship broken, or a noticeably different damage to one.
fn part_conditions_should_rollback(confirmed: &PartConditions, predicted: &PartConditions) -> bool {
    confirmed.iter().count() != predicted.iter().count()
        || confirmed
            .iter()
            .zip(predicted.iter())
            .any(|(a, b)| a.is_gone() != b.is_gone() || (a.current - b.current).abs() > 0.5)
}

impl Plugin for ProtocolPlugin {
    fn build(&self, app: &mut App) {
        // Inputs: our own `ShipInput` struct, rebroadcast so clients can predict other ships.
        // Sent once per tick rather than every frame: each message repeats the last few
        // anyway, and the server forwards every one of them to every client that sees the ship.
        app.add_plugins(InputPlugin::<ShipInput> {
            config: InputConfig {
                rebroadcast_inputs: true,
                send_interval: crate::shared::tick_duration(),
                ..default()
            },
        });

        app.add_channel::<LobbyChannel>(ChannelSettings {
            mode: ChannelMode::OrderedReliable(ReliableSettings::default()),
            ..default()
        })
        .add_direction(NetworkDirection::Bidirectional);
        app.register_message::<SetReadiness>()
            .add_direction(NetworkDirection::ClientToServer);
        app.register_message::<ProfileRequest>()
            .add_direction(NetworkDirection::ClientToServer);
        app.register_message::<OwnProfile>()
            .add_direction(NetworkDirection::ServerToClient);

        app.add_channel::<MachineAlarmChannel>(ChannelSettings {
            mode: ChannelMode::OrderedReliable(ReliableSettings::default()),
            ..default()
        })
        .add_direction(NetworkDirection::ServerToClient);
        app.register_message::<MachineAlarm>()
            .add_direction(NetworkDirection::ServerToClient);

        app.component::<Name>().replicate();
        app.component::<ServerMatch>().replicate();
        app.component::<ServerSettings>().replicate();
        app.component::<ServerRoster>().replicate();
        // Ships the server drives itself (local players on the host, AI) send no inputs:
        // clients predict them from their last replicated input. Ships of clients take
        // theirs from `ActionState<ShipInput>` every tick instead.
        app.component::<ShipInput>().replicate().predict();
        app.component::<PlayerId>().replicate();
        app.component::<Ship>().replicate();
        // Fixed for a ship's life; each side builds the stats and physics from it.
        app.component::<Fitting>().replicate();
        app.component::<ShipColor>().replicate();
        // The server's switches, for players' ships: every side assists the same ones.
        app.component::<CollisionAssist>().replicate();
        app.component::<TurnAssist>().replicate();
        app.component::<Asteroid>().replicate();
        app.component::<AsteroidShape>().replicate();

        // Simulation state that changes during predicted ticks must be predicted
        // (rolled back) too, or replays start from the wrong state.
        // Float state gets a tolerance: exact float equality between two machines would
        // trigger a rollback nearly every tick.
        app.component::<Health>()
            .replicate()
            .predict()
            .with_rollback_condition(|a: &Health, b: &Health| (a.current - b.current).abs() > 0.5);
        app.component::<Shield>()
            .replicate()
            .predict()
            .with_rollback_condition(|a: &Shield, b: &Shield| (a.charge - b.charge).abs() > 0.5);
        app.component::<HitZones>()
            .replicate()
            .predict()
            .with_rollback_condition(hit_zones_should_rollback);
        app.component::<PartConditions>()
            .replicate()
            .predict()
            .with_rollback_condition(part_conditions_should_rollback);
        app.component::<Turret>()
            .replicate()
            .predict()
            .with_rollback_condition(|a: &Turret, b: &Turret| {
                Rot2::radians(a.angle)
                    .angle_to(Rot2::radians(b.angle))
                    .abs()
                    > 0.01
            });
        app.component::<Weapons>().replicate().predict();
        app.component::<Brake>().replicate().predict();
        app.component::<HullTurn>().replicate().predict();
        // Set by the server's EMPs; counted down on every side.
        app.component::<ShipControls>().replicate().predict();
        // A predicted ion shot slows its target on every side at once.
        app.component::<Ionization>().replicate().predict();
        app.component::<PreviousShipInput>().replicate().predict();
        app.component::<TractorBeam>()
            .replicate()
            .predict()
            .with_rollback_condition(beam_should_rollback);
        app.component::<ShipInactive>().replicate().predict();
        app.component::<Pickup>().replicate();
        app.local_rollback::<PickupState>();
        app.component::<Transport>()
            .replicate()
            .predict()
            .with_rollback_condition(transport_should_rollback);
        app.component::<BeaconCharge>().replicate().predict();
        app.component::<Haul>().replicate().predict();
        app.component::<Exposure>().replicate().predict();
        // `Sight` and `BeamInput` are derived every tick on each side; not replicated.
        // `Sight` holds lost contacts, which build up over ticks, so it is rolled back with
        // the predicted world. Each side derives it from what it has, so a client's
        // never holds more than it already saw (PLAN §7.3).
        app.local_rollback::<Sight>();
        // The server's contacts of a player's ships, to that player only (`contacts`).
        app.component::<ServerContacts>().replicate();
        // What its prospectors found, likewise (`finds`).
        app.component::<ServerFinds>().replicate();
        // What a scan found out and that a ship was scanned, to that ship's player only. An AI
        // ship has none, so its scans stay on the server.
        app.component::<CargoScan>()
            .replicate_filtered::<With<KnowledgeOwner>>();
        app.component::<LastScanned>()
            .replicate_filtered::<With<KnowledgeOwner>>();
        // A rock's substances, which change only as it is shot at. A `HiddenVein` or a
        // `GasPocket` is never sent.
        app.component::<SubstanceDeposit>().replicate().predict();
        // What a ship carries is for a scanner bow to find out, so a player is sent only their
        // own ship's hold, and of every ship how full it is, as its pods show it.
        app.component::<Hold>()
            .replicate_filtered::<With<KnowledgeOwner>>()
            .predict();
        app.component::<HoldFill>().replicate();
        // Hang on the hull, and their fill strips and lamps show what is in them.
        app.component::<CanisterMounts>().replicate().predict();
        app.component::<ItemUse>().replicate().predict();
        // Clamping on, pushing and letting go are predicted; units are drilled by the server.
        app.component::<Clamp>().replicate().predict();
        // Set up by the server; clients see it tear loose in prediction. What a rig has in
        // store only the server changes.
        app.component::<Machine>().replicate().predict();
        app.component::<Rig>().replicate().predict();
        // Run by the server; a ship's moving substances in and out of its store is predicted.
        app.component::<Synthesizer>().replicate().predict();
        // Predicted, but the server alone puts what is packed up into the hold.
        app.component::<Packing>().replicate().predict();
        app.component::<Canister>()
            .replicate()
            .predict()
            .with_rollback_condition(|a: &Canister, b: &Canister| a != b);
        app.component::<Mine>().replicate().predict();
        app.component::<MineKind>().replicate();
        // The target is chosen by the server; steering and fuel are predicted.
        app.component::<Seeker>().replicate().predict();
        // Launched and retired by the server; a drone's flight is predicted.
        app.component::<Probe>().replicate().predict();
        app.component::<Flare>().replicate().predict();
        app.component::<Decoy>().replicate().predict();
        // The target is chosen by the server; latching, reeling and retreating are predicted.
        app.component::<Grappler>().replicate().predict();
        // The loot is chosen by the server, which takes it over at home; fetching and towing are
        // predicted.
        app.component::<Tug>().replicate().predict();
        // The store only changes on delivery, which the server makes.
        app.component::<Nest>().replicate();
        // The target is chosen by the server; sweep, aim and shots are predicted.
        app.component::<Sentry>()
            .replicate()
            .predict()
            .with_rollback_condition(sentry_should_rollback);
        // Only the server knows who did what to whom; clients show it.
        app.component::<HostileTo>().replicate();
        // Counted by the server, also those the ship's client doesn't have.
        app.component::<SentriesAtWork>().replicate();
        // Spots spent by a predicted salvage are predicted too. The loot behind them
        // (`DerelictLoot`) stays on the server. What open spots hold is public, and only the
        // server takes it out (clients predict the holds it goes into).
        app.component::<Derelict>().replicate().predict();
        app.component::<BroughtDown>().replicate();
        app.component::<HatchContents>().replicate();
        app.component::<Salvage>().replicate().predict();
        // Spawned and applied by the server only; clients just show it.
        app.component::<Explosion>().replicate();
        app.component::<Breakup>().replicate();
        // Placed by the server when a match starts and never changes, or dropped as smoke,
        // which thickens and thins out.
        app.component::<FogCloud>().replicate();
        // Placed by the server when a match starts and never changes; each side builds the
        // mesh, slices and static body from its slabs.
        app.component::<MegastructureSegment>().replicate();
        // Placed by the server when a match starts and never changes; clients check calls
        // against them (`charge_beacons` is predicted) and draw them.
        app.component::<ExtractionZone>().replicate();
        // Shots are pre-spawned: each client spawns the shots it predicts, and the server's
        // copy takes over the one with the same hash (see `shots`). A shot never changes after it
        // is fired; avian's components move it.
        app.component::<Projectile>().replicate();
        app.component::<WarpOut>().replicate();
        // The role changes only by the server's squad orders; clients just show it.
        app.component::<GuardShip>().replicate();
        app.component::<DataCoreAboard>().replicate();
        app.component::<GuardArrival>().replicate();
        // Dropped and scanned by the server only; clients just show it (the body is
        // predicted like a rock's).
        app.component::<GuardProbe>().replicate();
        // What a scout does is chosen by the server; its flight is predicted.
        app.component::<GuardScout>().replicate().predict();
        app.component::<ProjectileHit>().replicate();
        register_physics_state(app);
    }
}

// Physics state on the wire. Bodies make up most of the traffic (rocks above all), so their
// state goes in fixed point: about 14 bytes instead of 28. The steps are far below
// lightyear's rollback tolerances, so a client predicting from them stays as close to the
// server as before.

/// Millimetres per metre (positions) and per m/s (velocities); milliradians per rad/s.
const MILLI: f32 = 1000.0;
/// Steps per turn of a rotation: two bytes.
const ROTATION_STEPS: f32 = 65536.0;

/// In millimetres: three bytes per axis across the arena.
#[derive(Serialize, Deserialize, Clone, Copy)]
pub struct WirePosition([i32; 2]);
/// In steps of a turn ([`ROTATION_STEPS`]).
#[derive(Serialize, Deserialize, Clone, Copy)]
pub struct WireRotation([u8; 2]);
/// In mm/s.
#[derive(Serialize, Deserialize, Clone, Copy)]
pub struct WireLinearVelocity([i32; 2]);
/// In mrad/s.
#[derive(Serialize, Deserialize, Clone, Copy)]
pub struct WireAngularVelocity(i32);

fn milli(value: f32) -> i32 {
    (value * MILLI).round() as i32
}

fn from_milli(value: i32) -> f32 {
    value as f32 / MILLI
}

impl From<Position> for WirePosition {
    fn from(position: Position) -> Self {
        Self([milli(position.x), milli(position.y)])
    }
}

impl From<WirePosition> for Position {
    fn from(wire: WirePosition) -> Self {
        Position(Vec2::new(from_milli(wire.0[0]), from_milli(wire.0[1])))
    }
}

impl From<Rotation> for WireRotation {
    fn from(rotation: Rotation) -> Self {
        let turns = rotation.as_radians().rem_euclid(TAU) / TAU;
        let steps = (turns * ROTATION_STEPS).round() as u32 % ROTATION_STEPS as u32;
        Self((steps as u16).to_le_bytes())
    }
}

impl From<WireRotation> for Rotation {
    fn from(wire: WireRotation) -> Self {
        Rotation::radians(u16::from_le_bytes(wire.0) as f32 / ROTATION_STEPS * TAU)
    }
}

impl From<LinearVelocity> for WireLinearVelocity {
    fn from(velocity: LinearVelocity) -> Self {
        Self([milli(velocity.x), milli(velocity.y)])
    }
}

impl From<WireLinearVelocity> for LinearVelocity {
    fn from(wire: WireLinearVelocity) -> Self {
        LinearVelocity(Vec2::new(from_milli(wire.0[0]), from_milli(wire.0[1])))
    }
}

impl From<AngularVelocity> for WireAngularVelocity {
    fn from(velocity: AngularVelocity) -> Self {
        Self(milli(velocity.0))
    }
}

impl From<WireAngularVelocity> for AngularVelocity {
    fn from(wire: WireAngularVelocity) -> Self {
        AngularVelocity(from_milli(wire.0))
    }
}

fn lerp_linear_velocity(start: LinearVelocity, end: LinearVelocity, t: f32) -> LinearVelocity {
    LinearVelocity(start.lerp(end.0, t))
}

fn lerp_angular_velocity(start: AngularVelocity, end: AngularVelocity, t: f32) -> AngularVelocity {
    AngularVelocity(start.0 + (end.0 - start.0) * t)
}

/// What is sent with its `Position`: bodies, and what marks a spot without being one. Not every
/// `Position`, as avian gives colliders within a body one too.
type SentWithPosition = Or<(
    With<RigidBody>,
    With<Explosion>,
    With<Breakup>,
    With<WarpOut>,
    With<GuardArrival>,
    With<ProjectileHit>,
)>;

/// What `LightyearAvianPlugin` registers for Position mode (tolerances, interpolation and
/// correction rules), but through the wire types above.
fn register_physics_state(app: &mut App) {
    app.component::<Position>()
        .replicate_filtered_as::<WirePosition, SentWithPosition>()
        .predict()
        .with_rollback_condition(|a: &Position, b: &Position| a.distance(b.0) >= 0.01)
        .add_linear_interpolation()
        .add_correction();
    app.component::<Rotation>()
        .replicate_filtered_as::<WireRotation, With<RigidBody>>()
        .predict()
        .with_rollback_condition(|a: &Rotation, b: &Rotation| a.angle_between(*b) >= 0.01)
        .add_linear_interpolation()
        .add_correction();
    app.component::<LinearVelocity>()
        .replicate_filtered_as::<WireLinearVelocity, With<RigidBody>>()
        .predict()
        .with_rollback_condition(|a: &LinearVelocity, b: &LinearVelocity| a.distance(b.0) >= 0.15)
        .interpolate_with(InterpolationFns::no_history(lerp_linear_velocity))
        .add_correction_fn(lerp_linear_velocity);
    app.component::<AngularVelocity>()
        .replicate_filtered_as::<WireAngularVelocity, With<RigidBody>>()
        .predict()
        .with_rollback_condition(|a: &AngularVelocity, b: &AngularVelocity| {
            (a.0 - b.0).abs() >= 0.15
        })
        .interpolate_with(InterpolationFns::no_history(lerp_angular_velocity))
        .add_correction_fn(lerp_angular_velocity);
    // Visual correction blends the four together when a body has all of them.
    app.interpolate_bundle_with::<(Position, Rotation, LinearVelocity, AngularVelocity)>(
        InterpolationFns::interpolate_with_context(position_rotation::hermite),
    );
}

#[cfg(test)]
mod tests {
    use std::net::{Ipv4Addr, UdpSocket};
    use std::time::{Duration, Instant};

    use bevy::state::app::StatesPlugin;
    use bevy_replicon::shared::server_entity_map::ServerEntityMap;
    use kyper_sim::TICK_HZ;
    use kyper_sim::transport::WarpOutTraveller;
    use kyper_sim::weapon::ProjectileKind;
    use lightyear::prelude::server::ClientOf;

    use super::*;
    use crate::client::connect;
    use crate::server::{player_ship, start_server};
    use crate::test_session::Session;
    use crate::{
        ClientTransport, NetClientPlugin, NetServerPlugin, NetSharedPlugin, ServerTransport,
    };

    fn app(net_plugin: impl Plugin, role: SimRole) -> App {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, TransformPlugin, StatesPlugin))
            .add_plugins((net_plugin, NetSharedPlugin { role }))
            .insert_resource(MatchSettings {
                ai_count: 0,
                duration: Duration::MAX,
                seed: Some(1),
                ..default()
            });
        app.finish();
        app.cleanup();
        app
    }

    fn update_until(
        server: &mut App,
        client: &mut App,
        what: &str,
        mut done: impl FnMut(&mut World, &mut World) -> bool,
    ) {
        let start = Instant::now();
        while !done(server.world_mut(), client.world_mut()) {
            assert!(
                start.elapsed() < Duration::from_secs(20),
                "timed out waiting for {what}"
            );
            server.update();
            client.update();
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// A match in memory with one client, and the client's ship in the middle.
    fn match_in_memory() -> (Session, Entity) {
        let mut session = Session::start_match(1);
        let link = session.clients[0].1;
        let ship = spawn_client_ship(session.server.world_mut(), link, PeerId::Entity(1));
        (session, ship)
    }

    /// Ticks a session of one client until `done` with the server's world and the client's.
    fn tick_until(
        session: &mut Session,
        what: &str,
        mut done: impl FnMut(&mut World, &mut World) -> bool,
    ) {
        session.tick_until(what, |server, clients| {
            done(server, clients[0].0.world_mut())
        });
    }

    fn spawn_client_ship(server: &mut World, link: Entity, peer: PeerId) -> Entity {
        let ship_config = server.resource::<ShipConfig>().clone();
        let ship = spawn_ship(&mut server.commands(), &ship_config, Vec2::ZERO);
        server.flush();
        server.entity_mut(ship).insert(player_ship(link, peer));
        ship
    }

    /// A server running a match, a client that joined it over UDP, and the client's ship in the
    /// middle. In real time, for tests in which the client sends input or its link is slow:
    /// lightyear goes by the real clock there.
    fn joined_match() -> (App, App, Entity) {
        joined_match_with(None)
    }

    /// A [`joined_match`] in which what the server sends is delayed like this.
    fn joined_match_with(conditioner: Option<LinkConditionerConfig>) -> (App, App, Entity) {
        let port = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
            .and_then(|socket| socket.local_addr())
            .expect("a free UDP port")
            .port();
        let mut server = app(NetServerPlugin, SimRole::Server);
        let mut client = app(NetClientPlugin, SimRole::Client);
        start_server(
            &mut server.world_mut().commands(),
            ServerTransport::Udp { port },
        );
        server
            .world_mut()
            .resource_mut::<NextState<MatchState>>()
            .set(MatchState::Running);
        connect(
            &mut client.world_mut().commands(),
            ClientTransport::Udp { port, client_id: 1 },
            conditioner,
        )
        .expect("a client");
        update_until(
            &mut server,
            &mut client,
            "the client to join",
            |server, _| {
                server
                    .query_filtered::<(), (With<ClientOf>, With<Connected>)>()
                    .iter(server)
                    .len()
                    == 1
            },
        );

        let world = server.world_mut();
        let (link, peer) = world
            .query_filtered::<(Entity, &RemoteId), With<ClientOf>>()
            .single(world)
            .map(|(link, remote)| (link, remote.0))
            .expect("the client's link");
        let ship = spawn_client_ship(world, link, peer);
        (server, client, ship)
    }

    fn on_client(client: &World, entity: Entity) -> Option<Entity> {
        let entity_map = client.resource::<ServerEntityMap>();
        entity_map.to_client().get(&entity).copied()
    }

    /// What a rival carries stays on the server, but how full its hold is reaches the client, which
    /// weighs it by that and still predicts it using an item.
    #[test]
    fn a_client_does_not_know_what_a_rival_carries() {
        let (mut session, own) = match_in_memory();
        let world = session.server.world_mut();
        let hold_config = world.resource::<HoldConfig>().clone();
        let ship_config = world.resource::<ShipConfig>().clone();
        let rival = spawn_ship(&mut world.commands(), &ship_config, Vec2::new(12.0, 0.0));
        world.flush();
        world
            .entity_mut(rival)
            .insert((Name::new("Rival"), player_ship(rival, PeerId::Entity(9))));
        for (ship, units) in [(own, 20), (rival, 100)] {
            let mut hold = world.get_mut::<Hold>(ship).unwrap();
            hold.add_substances(Substances::of(SubstanceKind::Brack, units), &hold_config);
            assert!(hold.add(Thing::Item(ItemKind::ShieldCharge), &hold_config));
        }
        world.get_mut::<Shield>(rival).unwrap().charge = 1.0;

        tick_until(&mut session, "both ships", |server, client| {
            let (Some(own_copy), Some(copy)) = (on_client(client, own), on_client(client, rival))
            else {
                return false;
            };
            client.get::<Hold>(own_copy) == server.get::<Hold>(own)
                && client.get::<HoldFill>(copy) == server.get::<HoldFill>(rival)
                && client.get::<HoldFill>(copy).unwrap().share() > 0.5
                && client.get::<Mass>(copy).is_some_and(|mass| {
                    let on_server = server.get::<Mass>(rival).unwrap();
                    (mass.0 - on_server.0).abs() < 0.01 * on_server.0
                })
        });
        let copy = on_client(session.clients[0].0.world(), rival).unwrap();

        session
            .server
            .world_mut()
            .get_mut::<ShipInput>(rival)
            .unwrap()
            .use_item = Some(ItemKind::ShieldCharge);
        let is_using = |world: &World, ship| *world.get::<ItemUse>(ship).unwrap() != ItemUse::Idle;
        tick_until(&mut session, "the use", |_, client| is_using(client, copy));
        let mut ended = false;
        tick_until(&mut session, "its end on both sides", |server, client| {
            assert!(client.get::<Hold>(copy).is_none(), "the hold was sent");
            // Once ended, the use doesn't come back, nor does it stop in between.
            assert!(!(ended && is_using(client, copy)));
            ended |= !is_using(client, copy);
            assert!(!ended || client.get::<Shield>(copy).unwrap().charge > 1.0);
            ended && !is_using(server, rival)
        });
        let hold = session.server.world().get::<Hold>(rival).unwrap();
        assert_eq!(hold.count(ItemKind::ShieldCharge), 0);
    }

    /// A ship's colour reaches the clients, whether it comes with the ship or later.
    #[test]
    fn a_ships_color_reaches_other_clients() {
        let (mut session, _) = match_in_memory();
        let world = session.server.world_mut();
        world
            .resource_mut::<MatchSettings>()
            .ship_colors
            .insert("Other".into(), ShipColor::Pink);
        let ship_config = world.resource::<ShipConfig>().clone();
        let other = spawn_ship(&mut world.commands(), &ship_config, Vec2::new(6.0, 0.0));
        world.flush();
        world.entity_mut(other).insert((
            Name::new("Other"),
            Replicate::to_clients(NetworkTarget::All),
        ));
        for color in [ShipColor::Pink, ShipColor::Lime] {
            tick_until(&mut session, "the colour", |_, client| {
                on_client(client, other)
                    .is_some_and(|copy| client.get::<ShipColor>(copy) == Some(&color))
            });
            session
                .server
                .world_mut()
                .entity_mut(other)
                .insert(ShipColor::Lime);
        }
    }

    /// A rock slow enough to fall asleep on the server rests on the client too, which would
    /// otherwise carry it on by its last velocity.
    #[test]
    fn a_rock_asleep_on_the_server_rests_on_the_client() {
        use kyper_sim::asteroid::{AsteroidFieldConfig, AsteroidShape, asteroid_bundle};
        use kyper_sim::procedural_rock::RockFamily;

        let (mut session, _) = match_in_memory();
        let world = session.server.world_mut();
        let field = world.resource::<AsteroidFieldConfig>().clone();
        let shape = AsteroidShape::procedural(RockFamily::Boulder, 1, 2.0);
        let rock = world
            .spawn((
                asteroid_bundle(shape, &field, Vec2::new(20.0, 0.0), 0.0),
                LinearVelocity(Vec2::X * 0.1),
                AngularVelocity(0.1),
            ))
            .id();
        tick_until(&mut session, "the rock to sleep", |server, client| {
            server.get::<Sleeping>(rock).is_some()
                && server.get::<AngularVelocity>(rock) == Some(&AngularVelocity::ZERO)
                && on_client(client, rock).is_some()
        });
        for _ in 0..2 * TICK_HZ as u32 {
            session.tick();
        }
        assert!(session.server.world().get::<Sleeping>(rock).is_some());
        let client = session.clients[0].0.world();
        let copy = on_client(client, rock).unwrap();
        let there = session.server.world().get::<Position>(rock).unwrap().0;
        let (_, here) = client
            .get::<ConfirmedHistory<Position>>(copy)
            .and_then(ConfirmedHistory::newest_present)
            .unwrap();
        assert!(
            here.distance(there) < 0.05,
            "{here:?} on the client, {there} on the server"
        );
    }

    /// A chipped rock breaks apart: the client builds the pieces' meshes itself and gets the
    /// same slices as the server.
    #[test]
    fn pieces_of_a_chipped_rock_are_the_same_on_the_client() {
        use kyper_sim::asteroid::{AsteroidFieldConfig, AsteroidShape, asteroid_bundle};
        use kyper_sim::health::{Damage, DamageKind, HitArea};
        use kyper_sim::procedural_rock::RockFamily;
        use kyper_sim::slice::CrossSection;

        let (mut server, mut client, _) = joined_match();
        clear_arena(&mut server);
        let middle = Vec2::new(20.0, 0.0);
        let world = server.world_mut();
        let field = world.resource::<AsteroidFieldConfig>().clone();
        let shape = AsteroidShape::procedural(RockFamily::Boulder, 1, 5.0);
        let rock = world
            .spawn(asteroid_bundle(shape, &field, middle, 0.0))
            .id();
        let hit = |server: &mut App, from: Vec2, amount: f32| {
            server.world_mut().write_message(Damage {
                target: rock,
                amount,
                point: middle + from * 5.0,
                direction: -from,
                area: HitArea::Point,
                source: None,
                kind: DamageKind::Force,
            });
        };
        let cuts = |world: &World, rock: Entity| {
            world
                .get::<AsteroidShape>(rock)
                .map_or(0, |shape| shape.cuts.len())
        };
        for chip in 0..6 {
            hit(&mut server, Vec2::from_angle(chip as f32), 5.0);
        }
        update_until(&mut server, &mut client, "the chips", |server, client| {
            cuts(server, rock) >= 4
                && on_client(client, rock)
                    .is_some_and(|copy| cuts(client, copy) == cuts(server, rock))
        });

        hit(&mut server, Vec2::X, 10_000.0);
        let mut pieces = Vec::new();
        update_until(&mut server, &mut client, "the pieces", |server, client| {
            pieces = server
                .query_filtered::<Entity, With<Asteroid>>()
                .iter(server)
                .collect();
            !pieces.contains(&rock)
                && pieces.iter().all(|&piece| {
                    on_client(client, piece)
                        .is_some_and(|copy| client.get::<CrossSection>(copy).is_some())
                })
        });
        assert_eq!(pieces.len(), 2);
        for piece in pieces {
            let copy = on_client(client.world(), piece).unwrap();
            assert!(cuts(server.world(), piece) > 1);
            assert_eq!(
                client.world().get::<CrossSection>(copy),
                server.world().get::<CrossSection>(piece)
            );
        }
    }

    /// Everything the server sends that has a `Position` there has the same one on the client:
    /// the bodies of a match, and what marks a spot without being a body.
    #[test]
    fn everything_with_a_position_arrives_with_it() {
        let (mut session, ship) = match_in_memory();
        let world = session.server.world_mut();

        // Near the ship, or the explosion and the break-up wouldn't be sent.
        let spot = Position(Vec2::new(12.5, -7.25));
        let until_tick = u64::MAX;
        let explosion = Explosion {
            burst: Burst::Blast(Blast {
                radius: 1.0,
                damage: 0.0,
                impulse: 0.0,
            }),
            until_tick,
        };
        let breakup = Breakup {
            of: Breakable::Grappler,
            velocity: Vec2::X,
            radius: 0.45,
            until_tick,
        };
        let warp_out = WarpOut {
            traveller: WarpOutTraveller::Ship,
            direction: Dir2::Y,
            until_tick,
        };
        let guard_arrival = GuardArrival {
            inward: Dir2::Y,
            ships: vec![spot.0],
            tick: 0,
            until_tick,
        };
        let projectile_hit = ProjectileHit {
            target: ship,
            surface: HitSurface::Hull,
            direction: Dir2::Y,
            kind: ProjectileKind::Bolt,
            until_tick,
        };
        let marked_spots = [
            ("Explosion", world.spawn((explosion, spot)).id()),
            ("Breakup", world.spawn((breakup, spot)).id()),
            ("WarpOut", world.spawn((warp_out, spot)).id()),
            ("GuardArrival", world.spawn((guard_arrival, spot)).id()),
            ("ProjectileHit", world.spawn((projectile_hit, spot)).id()),
        ];
        tick_until(&mut session, "the spots", |_, client| {
            marked_spots
                .iter()
                .all(|&(_, entity)| on_client(client, entity).is_some())
        });

        let client = session.clients[0].0.world();
        for (kind, entity) in marked_spots {
            let copy = on_client(client, entity).expect("it arrived");
            assert_eq!(client.get::<Position>(copy), Some(&spot), "{kind}");
        }
        let world = session.server.world_mut();
        let mut positioned =
            world.query_filtered::<(Entity, &Position, NameOrEntity), With<Replicate>>();
        let mut bodies = 0;
        for (entity, position, name) in positioned.iter(world) {
            // The client isn't sent what its ship can't perceive.
            let Some(copy) = on_client(client, entity) else {
                continue;
            };
            bodies += 1;
            let arrived = client.get::<Position>(copy);
            // Bodies drift on while their state is under way.
            assert!(
                arrived.is_some_and(|arrived| arrived.distance(position.0) < 2.0),
                "{name}: {arrived:?} instead of {position:?}"
            );
        }
        assert!(bodies > marked_spots.len() + 1, "the match has no bodies");

        // The server's assist switches count, also ones flipped during the match.
        for (assist, turn_assist) in [
            (CollisionAssist::On, TurnAssist::Off),
            (CollisionAssist::Off, TurnAssist::On),
        ] {
            session
                .server
                .world_mut()
                .resource_mut::<CollisionAssistConfig>()
                .player_ships = assist;
            session
                .server
                .world_mut()
                .resource_mut::<TurnAssistConfig>()
                .player_ships = turn_assist;
            tick_until(&mut session, "the switch", |_, client| {
                on_client(client, ship).is_some_and(|copy| {
                    client.get::<CollisionAssist>(copy) == Some(&assist)
                        && client.get::<TurnAssist>(copy) == Some(&turn_assist)
                })
            });
        }
    }

    /// A client sees a drone it perceives break up when it is destroyed, but not when it only
    /// gets out of its perception, nor one destroyed out there.
    #[test]
    fn only_a_perceived_drone_destroyed_breaks_up_on_the_client() {
        use kyper_sim::grappler::grappler_bundle;
        use kyper_sim::health::{Damage, DamageKind, HitArea};

        fn breakups(client: &mut World) -> Vec<(Breakable, Vec2)> {
            client
                .query::<(&Breakup, &Position)>()
                .iter(client)
                .map(|(breakup, position)| (breakup.of, position.0))
                .collect()
        }
        fn destroy(server: &mut World, target: Entity) {
            server.write_message(Damage {
                target,
                amount: 1000.0,
                point: Vec2::ZERO,
                direction: Vec2::X,
                area: HitArea::Point,
                source: None,
                kind: DamageKind::Force,
            });
        }

        let (mut session, _) = match_in_memory();
        let config = session.server.world().resource::<GrapplerConfig>().clone();
        let [leaving, staying] = [Vec2::new(5.0, 3.0), Vec2::new(-5.0, 3.0)].map(|at| {
            session
                .server
                .world_mut()
                .spawn(grappler_bundle(&config, at))
                .id()
        });
        tick_until(&mut session, "the drones", |_, client| {
            [leaving, staying]
                .iter()
                .all(|&drone| on_client(client, drone).is_some())
        });

        // Out of perception: gone from the client, still there on the server.
        let mut position = session
            .server
            .world_mut()
            .get_mut::<Position>(leaving)
            .unwrap();
        position.0 = Vec2::new(0.0, 900.0);
        tick_until(&mut session, "one to leave", |_, client| {
            assert_eq!(breakups(client), []);
            on_client(client, leaving).is_none()
        });
        assert!(session.server.world().get_entity(leaving).is_ok());

        // Destroyed out there, nothing of it reaches the client. The one nearby, destroyed right
        // after, shows that what was sent has arrived.
        destroy(session.server.world_mut(), leaving);
        tick_until(&mut session, "it to break", |server, _| {
            server.get_entity(leaving).is_err()
        });
        assert_eq!(breakups(session.server.world_mut()).len(), 1);
        destroy(session.server.world_mut(), staying);
        tick_until(&mut session, "a break-up", |_, client| {
            !breakups(client).is_empty()
        });
        let broken = breakups(session.clients[0].0.world_mut());
        assert_eq!(broken.len(), 1, "{broken:?}");
        let (of, at) = broken[0];
        assert_eq!(of, Breakable::Grappler);
        assert!(at.length() < 100.0, "the one nearby: {at}");
    }

    /// Despawns the match's rocks, hazards, wrecks and megastructure, so that nothing gets in
    /// the way of the ship in the middle.
    fn clear_arena(server: &mut App) {
        use kyper_sim::megastructure::MegastructureSegment;

        let world = server.world_mut();
        let field: Vec<Entity> = world
            .query_filtered::<Entity, (
                Or<(
                    With<Asteroid>,
                    With<Observable>,
                    With<Derelict>,
                    With<MegastructureSegment>,
                )>,
                Without<Ship>,
            )>()
            .iter(world)
            .collect();
        for entity in field {
            world.despawn(entity);
        }
    }

    /// A rival behind a rock, out of hearing, tows a canister that another rock hides. Both are
    /// sent only while part of the beam between them is in view, and are never seen.
    #[test]
    fn a_hidden_ship_is_sent_while_its_beam_is_in_view() {
        use crate::interest::{Interest, LINGER_TICKS};
        use kyper_sim::asteroid::{AsteroidFieldConfig, asteroid_bundle};
        use kyper_sim::canister::canister_bundle;

        let (mut session, ship) = match_in_memory();
        clear_arena(&mut session.server);
        let world = session.server.world_mut();
        let rock_config = world.resource::<AsteroidFieldConfig>().clone();
        for (at, radius) in [(Vec2::new(25.0, 0.0), 8.0), (Vec2::new(25.0, 21.0), 5.0)] {
            let shape = AsteroidShape::procedural(RockFamily::Boulder, 7, radius);
            world.spawn(asteroid_bundle(shape, &rock_config, at, 0.0));
        }
        let ship_config = world.resource::<ShipConfig>().clone();
        let rival = spawn_ship(&mut world.commands(), &ship_config, Vec2::new(45.0, 0.0));
        world.flush();
        let canister_config = world.resource::<CanisterConfig>().clone();
        let canister = world
            .spawn(canister_bundle(
                &canister_config,
                Canister::unowned(Substances::default()),
                Vec2::new(45.0, 36.0),
                Rot2::IDENTITY,
            ))
            .id();

        let fire = |server: &mut App, aim: Vec2, beam: bool| {
            server.world_mut().entity_mut(rival).insert(ShipInput {
                aim,
                beam,
                ..default()
            });
        };
        let sent = |server: &mut World| {
            let interest = server.query::<&Interest>().single(server).unwrap();
            [rival, canister].map(|entity| interest.shows(entity))
        };
        let tick = |server: &World| server.resource::<SimTick>().0;
        let assert_unseen = |server: &World, client: &World| {
            let sight = server.get::<Sight>(ship).unwrap();
            assert_eq!(sight.clarity(rival), 0.0);
            if let (Some(ship), Some(rival)) = (on_client(client, ship), on_client(client, rival)) {
                let sight = client.get::<Sight>(ship);
                assert!(sight.is_none_or(|sight| sight.clarity(rival) == 0.0));
            }
        };

        // Behind the rock all along: no reason to send it.
        fire(&mut session.server, Vec2::X, true);
        tick_until(&mut session, "the start to pass", |server, _| {
            sent(server) == [false; 2]
                && matches!(
                    server.get::<TractorBeam>(rival),
                    Some(TractorBeam::Searching { .. })
                )
        });
        let started = tick(session.server.world());
        tick_until(&mut session, "a second to pass", |server, client| {
            assert_eq!(sent(server), [false; 2], "its beam is out of view");
            assert_unseen(server, client);
            tick(server) > started + LINGER_TICKS
        });

        // Onto the canister, past the edge of the rock.
        fire(&mut session.server, Vec2::Y, true);
        tick_until(&mut session, "both ends", |server, client| {
            assert_unseen(server, client);
            on_client(client, rival).is_some_and(|rival| {
                let beam = client.get::<TractorBeam>(rival);
                on_client(client, canister).is_some()
                    && beam.and_then(TractorBeam::target) == on_client(client, canister)
            })
        });

        fire(&mut session.server, Vec2::Y, false);
        let released = tick(session.server.world());
        tick_until(&mut session, "both to go", |server, client| {
            assert_unseen(server, client);
            on_client(client, rival).is_none() && on_client(client, canister).is_none()
        });
        let lingered = tick(session.server.world()) - released;
        assert!(lingered >= LINGER_TICKS - 8, "{lingered}");
    }

    /// A rival behind a rock, out of hearing, is sent for as long as what shines on it, or what
    /// that lights, comes into view past the rock, and never seen. Shots that leave the rock's
    /// cover are sent without their hidden shooter.
    #[test]
    fn a_hidden_ship_is_sent_while_its_effects_are_in_view() {
        use crate::interest::{Interest, LINGER_TICKS};
        use kyper_sim::asteroid::{AsteroidFieldConfig, asteroid_bundle};

        let (mut session, ship) = match_in_memory();
        clear_arena(&mut session.server);
        let world = session.server.world_mut();
        let rock_config = world.resource::<AsteroidFieldConfig>().clone();
        let shape = AsteroidShape::procedural(RockFamily::Boulder, 7, 8.0);
        world.spawn(asteroid_bundle(
            shape,
            &rock_config,
            Vec2::new(25.0, 0.0),
            0.0,
        ));
        let ship_config = world.resource::<ShipConfig>().clone();
        let deep = Vec2::new(70.0, 0.0);
        let near_the_edge = Vec2::new(70.0, 13.5);
        let rival = spawn_ship(&mut world.commands(), &ship_config, deep);
        world.flush();

        // Holds the rival at `at` for `ticks`, whatever it does; whether it was sent at the end,
        // and whether any shot was at any time.
        let mut hold = |at: Vec2, weapon: WeaponKind, input: ShipInput, ticks: u64| {
            let world = session.server.world_mut();
            world
                .entity_mut(rival)
                .insert((input, Weapons::new(weapon)));
            let mut shot_arrived = false;
            for _ in 0..ticks {
                let world = session.server.world_mut();
                world.get_mut::<Position>(rival).unwrap().0 = at;
                world.get_mut::<LinearVelocity>(rival).unwrap().0 = Vec2::ZERO;
                session.tick();
                let sight = session.server.world().get::<Sight>(ship).unwrap();
                assert_eq!(sight.clarity(rival), 0.0);
                let client = session.clients[0].0.world_mut();
                let mut shots = client.query::<&Projectile>();
                shot_arrived |= shots.iter(client).next().is_some();
            }
            let world = session.server.world_mut();
            let interest = world.query::<&Interest>().single(world).unwrap();
            (interest.shows(rival), shot_arrived)
        };
        let forget = 2 * LINGER_TICKS;
        let idle = ShipInput::default();
        let thrusting = ShipInput {
            steering: Steering::Absolute { thrust: Vec2::X },
            ..default()
        };
        let firing = |aim| ShipInput {
            aim,
            fire: true,
            ..default()
        };
        let laser = WeaponKind::MiningLaser;
        assert_eq!(hold(deep, laser, idle.clone(), forget), (false, false));
        assert!(!hold(deep, laser, thrusting.clone(), forget).0);
        assert!(!hold(near_the_edge, laser, idle.clone(), forget).0);
        assert!(hold(near_the_edge, laser, thrusting, 16).0, "its flame");

        assert!(!hold(deep, laser, firing(Vec2::X), forget).0);
        assert!(
            hold(near_the_edge, laser, firing(Vec2::Y), 64).0,
            "its laser"
        );

        assert!(!hold(deep, laser, idle.clone(), forget).0);
        assert_eq!(
            hold(deep, WeaponKind::Cannon, firing(Vec2::X), forget),
            (false, false),
            "shots that stay behind the rock"
        );
        assert_eq!(
            hold(deep, WeaponKind::Cannon, firing(Vec2::Y), forget),
            (false, true),
            "shots that come out from behind it"
        );
    }

    /// Something hidden is sent when it is hit and the hit's flash comes into view.
    #[test]
    fn a_hidden_ship_is_sent_with_a_hit_in_view() {
        use crate::interest::Interest;
        use kyper_sim::asteroid::{AsteroidFieldConfig, asteroid_bundle};
        use kyper_sim::weapon::{HitSurface, ProjectileHit};

        for (y, is_in_view) in [(0.0, false), (13.5, true)] {
            let (mut session, _) = match_in_memory();
            clear_arena(&mut session.server);
            let world = session.server.world_mut();
            let rock_config = world.resource::<AsteroidFieldConfig>().clone();
            let shape = AsteroidShape::procedural(RockFamily::Boulder, 7, 8.0);
            world.spawn(asteroid_bundle(
                shape,
                &rock_config,
                Vec2::new(25.0, 0.0),
                0.0,
            ));
            let ship_config = world.resource::<ShipConfig>().clone();
            let at = Vec2::new(70.0, y);
            let rival = spawn_ship(&mut world.commands(), &ship_config, at);
            world.flush();
            let sent = |session: &mut Session| {
                let world = session.server.world_mut();
                let interest = world.query::<&Interest>().single(world).unwrap();
                interest.shows(rival)
            };
            for _ in 0..8 {
                session.tick();
            }
            assert!(!sent(&mut session));
            let world = session.server.world_mut();
            let until_tick = world.resource::<SimTick>().0 + 16;
            world.spawn((
                Position(at),
                ProjectileHit {
                    target: rival,
                    surface: HitSurface::Shield,
                    direction: Dir2::X,
                    kind: ProjectileKind::Bolt,
                    until_tick,
                },
            ));
            for _ in 0..8 {
                session.tick();
            }
            assert_eq!(sent(&mut session), is_in_view);
            let client = session.clients[0].0.world_mut();
            let hits = client.query::<&ProjectileHit>().iter(client).count();
            assert_eq!(hits, usize::from(is_in_view));
        }
    }

    /// A client sees which of a ship's parts are damaged and broken, and its copy of the ship
    /// gives as little as the server's.
    #[test]
    fn damaged_parts_arrive_on_the_client() {
        let (mut session, ship) = match_in_memory();
        tick_until(&mut session, "the ship", |_, client| {
            on_client(client, ship).is_some_and(|copy| client.get::<PartConditions>(copy).is_some())
        });
        let shares = [0.0, 0.5];
        session
            .server
            .world_mut()
            .get_mut::<PartConditions>(ship)
            .expect("the ship's parts")
            .set_shares(&shares);
        tick_until(&mut session, "the damage", |server, client| {
            let copy = on_client(client, ship).expect("the ship");
            server.get::<PartConditions>(ship) == client.get::<PartConditions>(copy)
                && server.get::<ShipOutput>(ship) == client.get::<ShipOutput>(copy)
        });
        let client = session.clients[0].0.world();
        let copy = on_client(client, ship).expect("the ship");
        let output = client.get::<ShipOutput>(copy).expect("its output");
        let stats = client.get::<ShipStats>(copy).expect("its stats");
        assert_ne!(output, &stats.whole);
    }

    /// Two wrecks alike but for what is in them look the same to a client while they are sealed,
    /// and open in the same time. Once its ship has opened a hatch, the client learns what is in it
    /// while it can still tell that it was its ship (`discovery.rs` in the client).
    #[test]
    fn a_sealed_hatch_gives_nothing_away() {
        use kyper_sim::material::{MaterialKind, Materials};
        use kyper_sim::rarity::Rarity;
        use kyper_sim::salvage::{DerelictLoot, Loot, Stowage, derelict_bundle};
        use kyper_sim::valuable::Valuable;
        use lightyear::prelude::input::native::ActionState;

        let latency = LinkConditionerConfig {
            incoming_latency: Duration::from_millis(100),
            ..default()
        };
        let (mut server, mut client, ship) = joined_match_with(Some(latency));
        let core = Stowage {
            loot: Loot::Valuable(Valuable::DataCore(Rarity::Legendary)),
            materials: Materials::of(MaterialKind::Scrap, 4),
        };
        for app in [&mut server, &mut client] {
            app.world_mut().resource_mut::<SalvageConfig>().wreck_ticks = 48;
        }
        let world = server.world_mut();
        let salvage = world.resource::<SalvageConfig>().clone();
        let modules = world.resource::<ModuleConfig>().clone();
        let [rich, empty] = [(12.0, core), (-12.0, Stowage::EMPTY)].map(|(x, loot)| {
            let mut rng = SimRng::from_seed(1);
            let position = Vec2::new(x, 0.0);
            let wreck = DerelictKind::Wreck;
            let bundle = derelict_bundle(&mut rng, &salvage, &modules, wreck, position, 0.0);
            let wreck = world.spawn(bundle).id();
            world
                .get_mut::<DerelictLoot>(wreck)
                .expect("its loot")
                .0
                .fill(loot);
            wreck
        });
        update_until(&mut server, &mut client, "the wrecks", |_, client| {
            on_client(client, ship)
                .is_some_and(|ship| client.get::<ActionState<ShipInput>>(ship).is_some())
                && [rich, empty].iter().all(|&wreck| {
                    on_client(client, wreck)
                        .is_some_and(|copy| client.get::<HatchContents>(copy).is_some())
                })
        });
        let own = on_client(client.world(), ship).unwrap();
        let copies = [rich, empty].map(|wreck| on_client(client.world(), wreck).unwrap());
        let seen = copies.map(|copy| {
            let copy = client.world().entity(copy);
            assert!(!copy.contains::<DerelictLoot>());
            let contents = copy.get::<HatchContents>().unwrap().clone();
            assert!(contents.0.iter().all(Option::is_none), "{contents:?}");
            (copy.get::<Derelict>().unwrap().clone(), contents)
        });
        assert_eq!(seen[0], seen[1]);

        let mut opening_ticks = Vec::new();
        for (wreck, copy, aim, loot) in [
            (rich, copies[0], Vec2::X, core),
            (empty, copies[1], Vec2::NEG_X, Stowage::EMPTY),
        ] {
            let press = |client: &mut World, beam: bool| {
                client.get_mut::<ActionState<ShipInput>>(own).unwrap().0 = ShipInput {
                    aim,
                    beam,
                    ..default()
                };
            };
            press(client.world_mut(), true);
            update_until(&mut server, &mut client, "the salvage", |server, client| {
                let salvage = server.get::<Salvage>(ship).unwrap();
                if let Salvage::Working {
                    body, done_tick, ..
                } = *salvage
                    && body == wreck
                {
                    let ticks = done_tick - server.resource::<SimTick>().0;
                    opening_ticks.push(ticks);
                    return true;
                }
                press(client, true);
                false
            });
            let mut last_worked = None;
            update_until(
                &mut server,
                &mut client,
                "the contents",
                |server, client| {
                    let confirmed = client.get::<ConfirmedHistory<Salvage>>(own);
                    let confirmed = confirmed.and_then(|confirmed| confirmed.newest_present());
                    if confirmed.and_then(|(_, salvage)| salvage.hatch()) == Some((copy, 0)) {
                        last_worked = Some(server.resource::<SimTick>().0);
                    }
                    let contents = client.get::<HatchContents>(copy).unwrap();
                    contents.revealed(0).is_some()
                },
            );
            let contents = client.world().get::<HatchContents>(copy).unwrap();
            assert_eq!(contents.revealed(0), Some(loot));
            assert_eq!(contents.revealed(1), None, "the next one is still sealed");
            let last_worked = last_worked.expect("the ship opened it");
            let late_by = server.world().resource::<SimTick>().0 - last_worked;
            assert!(late_by < TICK_HZ as u64, "{late_by} ticks");
            press(client.world_mut(), false);
            update_until(&mut server, &mut client, "the beam's end", |server, _| {
                *server.get::<Salvage>(ship).unwrap() == Salvage::Idle
                    && *server.get::<TractorBeam>(ship).unwrap() == TractorBeam::Idle
            });
        }
        let [with_core, with_nothing] = opening_ticks[..] else {
            panic!("two openings: {opening_ticks:?}");
        };
        assert!(with_core.abs_diff(with_nothing) <= 8, "{opening_ticks:?}");
    }

    /// A beamed pickup a client takes flies in smoothly on its own screen, over a slow link,
    /// is gone there when it reaches the ship, and ends up once in the hold on both sides.
    #[test]
    fn a_client_predicts_a_pickup_flying_in() {
        use kyper_sim::hold::Hold;
        use kyper_sim::input::InventoryAction;
        use kyper_sim::pickup::pickup_physics;
        use lightyear::prelude::input::native::ActionState;

        let latency = LinkConditionerConfig {
            incoming_latency: Duration::from_millis(100),
            ..default()
        };
        let (mut server, mut client, ship) = joined_match_with(Some(latency));
        let config = server.world().resource::<PickupConfig>().clone();
        let kit = server
            .world_mut()
            .spawn((
                Pickup::Item(ItemKind::RepairKit),
                pickup_physics(&config),
                Position(Vec2::new(0.0, 25.0)),
            ))
            .id();
        update_until(&mut server, &mut client, "the pickup", |_, client| {
            on_client(client, ship)
                .is_some_and(|ship| client.get::<ActionState<ShipInput>>(ship).is_some())
                && on_client(client, kit).is_some()
        });
        let own = on_client(client.world(), ship).unwrap();
        let shown = on_client(client.world(), kit).unwrap();
        let press = |client: &mut World, beam: bool, inventory: Option<InventoryAction>| {
            client.get_mut::<ActionState<ShipInput>>(own).unwrap().0 = ShipInput {
                aim: Vec2::Y,
                beam,
                inventory,
                ..default()
            };
        };
        press(client.world_mut(), true, None);
        update_until(&mut server, &mut client, "both beams", |server, client| {
            client.get::<TractorBeam>(own).unwrap().target() == Some(shown)
                && server.get::<TractorBeam>(ship).unwrap().target() == Some(kit)
        });
        press(client.world_mut(), true, Some(InventoryAction::Take(shown)));
        update_until(&mut server, &mut client, "the pull", |_, client| {
            client.get::<TractorBeam>(own).unwrap().taking_in() == Some(shown)
        });
        press(client.world_mut(), false, None);

        let kits = |world: &World, ship: Entity| {
            world.get::<Hold>(ship).unwrap().count(ItemKind::RepairKit)
        };
        let distance = |client: &World| {
            let at = |entity| client.get::<Position>(entity).unwrap().0;
            at(shown).distance(at(own))
        };
        let mut last_distance = distance(client.world());
        update_until(&mut server, &mut client, "it to arrive", |_, client| {
            let state = client.get::<PickupState>(shown);
            if state != Some(&PickupState::Loose) {
                return true;
            }
            let now = distance(client);
            assert!(now < last_distance + 0.5, "back: {last_distance} -> {now}");
            last_distance = now;
            assert_eq!(kits(client, own), 0);
            false
        });
        assert_eq!(
            client.world().get::<PickupState>(shown),
            Some(&PickupState::Stowed)
        );
        // From here on it never shows again and the hold keeps it, until the server's despawn.
        update_until(&mut server, &mut client, "the despawn", |_, client| {
            assert_eq!(kits(client, own), 1);
            let state = client.get::<PickupState>(shown);
            assert_ne!(state, Some(&PickupState::Loose));
            state.is_none()
        });
        assert_eq!(kits(server.world(), ship), 1);
    }

    /// A client with room for a part of a chunk of substances takes that part: the hold fills up at
    /// once and stays full, and the rest stays loose on both sides.
    #[test]
    fn a_client_takes_a_part_of_a_chunk_of_substances() {
        use kyper_sim::hold::Hold;
        use kyper_sim::input::InventoryAction;
        use kyper_sim::pickup::pickup_physics;
        use lightyear::prelude::input::native::ActionState;

        let (mut server, mut client, ship) = joined_match_with(None);
        let config = server.world().resource::<PickupConfig>().clone();
        let chunk = server
            .world_mut()
            .spawn((
                Pickup::Substances {
                    kind: SubstanceKind::Halcene,
                    units: 10,
                },
                pickup_physics(&config),
                Position(Vec2::new(0.0, 25.0)),
            ))
            .id();
        let hold_config = server.world().resource::<HoldConfig>().clone();
        let capacity = {
            let mut hold = server.world_mut().get_mut::<Hold>(ship).unwrap();
            let room = hold.room_for_substances(&hold_config);
            hold.add_up_to(
                Thing::Substance(SubstanceKind::Brack),
                room - 4,
                &hold_config,
            );
            hold.substances().units() + 4
        };
        let held =
            |world: &World, ship: Entity| world.get::<Hold>(ship).unwrap().substances().units();
        update_until(&mut server, &mut client, "the chunk", |_, client| {
            on_client(client, chunk).is_some()
                && on_client(client, ship).is_some_and(|own| {
                    client.get::<ActionState<ShipInput>>(own).is_some()
                        && held(client, own) == capacity - 4
                })
        });
        let own = on_client(client.world(), ship).unwrap();
        let shown = on_client(client.world(), chunk).unwrap();
        let press = |client: &mut World, inventory: Option<InventoryAction>| {
            client.get_mut::<ActionState<ShipInput>>(own).unwrap().0 = ShipInput {
                aim: Vec2::Y,
                beam: true,
                inventory,
                ..default()
            };
        };
        press(client.world_mut(), None);
        update_until(&mut server, &mut client, "both beams", |server, client| {
            client.get::<TractorBeam>(own).unwrap().target() == Some(shown)
                && server.get::<TractorBeam>(ship).unwrap().target() == Some(chunk)
        });
        press(client.world_mut(), Some(InventoryAction::Take(shown)));
        let units = |world: &World, chunk: Entity| world.get::<Pickup>(chunk).unwrap().units();
        update_until(&mut server, &mut client, "a part", |_, client| {
            units(client, shown) == 6
        });
        let mut updates = 0;
        update_until(&mut server, &mut client, "a while", |_, client| {
            assert_eq!(held(client, own), capacity);
            let state = client.get::<PickupState>(shown);
            assert_eq!(state, Some(&PickupState::Loose));
            updates += 1;
            updates > 100
        });
        assert_eq!(held(server.world(), ship), capacity);
        assert_eq!(units(server.world(), chunk), 6);
    }

    /// A client steals the rig of a rival it can't see: it knows whose it is, sees itself pack
    /// it up, and gets it once. Only the owner is told, however far off.
    #[test]
    fn a_client_steals_a_rig_and_hears_of_its_own() {
        use kyper_sim::hold::Hold;
        use lightyear::prelude::input::native::ActionState;

        #[derive(Resource, Default)]
        struct Heard(Vec<MachineAlarm>);

        let (mut server, mut client, ship) = joined_match();
        clear_arena(&mut server);
        client.init_resource::<Heard>().add_systems(
            Last,
            |mut alarms: MessageReader<MachineAlarm>, mut heard: ResMut<Heard>| {
                heard.0.extend(alarms.read().cloned());
            },
        );
        let world = server.world_mut();
        world.resource_mut::<MachineConfig>().steal_ticks = 64;
        world.entity_mut(ship).insert(Name::new("Client"));
        client
            .world_mut()
            .resource_mut::<MachineConfig>()
            .steal_ticks = 64;
        let body = world.resource::<RigConfig>().mining.body.clone();
        let rig_of = |owner: &str, at: Vec2| {
            (
                Rig {
                    store: Substances::of(SubstanceKind::Brack, 5),
                },
                Machine {
                    kind: MachineKind::Rig(RigKind::Mining),
                    owner: Owner::Ship(Name::new(owner.to_string())),
                    state: MachineState::Loose,
                },
                kyper_sim::machine::machine_physics(&body),
                Health::new(body.max_health),
                Position(at),
            )
        };
        let rivals = world.spawn(rig_of("Rival", Vec2::new(0.0, 12.0))).id();
        let own = world.spawn(rig_of("Client", Vec2::new(0.0, -180.0))).id();
        update_until(&mut server, &mut client, "the rig", |_, client| {
            on_client(client, ship)
                .is_some_and(|ship| client.get::<ActionState<ShipInput>>(ship).is_some())
                && on_client(client, rivals)
                    .is_some_and(|rig| client.get::<RigidBody>(rig).is_some())
        });
        let own_ship = on_client(client.world(), ship).unwrap();
        let shown = on_client(client.world(), rivals).unwrap();
        let machine = client.world().get::<Machine>(shown).unwrap();
        assert_eq!(machine.owner, Owner::Ship(Name::new("Rival")));
        client
            .world_mut()
            .get_mut::<ActionState<ShipInput>>(own_ship)
            .unwrap()
            .0 = ShipInput {
            aim: Vec2::Y,
            beam: true,
            attach: true,
            ..default()
        };
        update_until(
            &mut server,
            &mut client,
            "the packing",
            |_, client| matches!(client.get::<Packing>(own_ship), Some(Packing::Working { machine, .. }) if *machine == shown),
        );
        let rigs =
            |world: &World, ship| world.get::<Hold>(ship).unwrap().count(ItemKind::MiningRig);
        update_until(&mut server, &mut client, "the rig aboard", |_, client| {
            rigs(client, own_ship) == 1 && client.query::<&Machine>().iter(client).next().is_none()
        });
        assert_eq!(rigs(server.world(), ship), 1);
        assert_eq!(
            client.world().get::<Packing>(own_ship),
            Some(&Packing::Idle)
        );

        // Its own, out there and never sent, is destroyed.
        assert!(on_client(client.world(), own).is_none());
        server.world_mut().write_message(kyper_sim::health::Damage {
            target: own,
            amount: 1000.0,
            point: Vec2::ZERO,
            direction: Vec2::X,
            area: kyper_sim::health::HitArea::Point,
            source: None,
            kind: kyper_sim::health::DamageKind::Force,
        });
        update_until(&mut server, &mut client, "the alarm", |_, client| {
            !client.resource::<Heard>().0.is_empty()
        });
        assert_eq!(
            client.world().resource::<Heard>().0,
            [MachineAlarm {
                owner: Name::new("Client"),
                kind: MachineKind::Rig(RigKind::Mining),
                trouble: MachineTrouble::Destroyed,
            }]
        );
    }
}
