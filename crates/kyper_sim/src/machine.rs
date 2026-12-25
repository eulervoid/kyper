//! Machines (`docs/PLAN.md` §6.4, §12.5): what works on its own, most of them on rocks. Players
//! set them up; the arena has sentries of its own. What they have in common is here: whose it
//! is, the weld onto its rock, its work lights and noise ([`crate::noise`]), packing it up, and
//! telling its owner about trouble. What a machine does is its own module's ([`crate::rig`],
//! [`crate::depot`], [`crate::synthesizer`], [`crate::sentry`]).
//!
//! A ship packs a machine up into its hold ([`Packing`]) by holding it on its beam and the
//! attach button down: that takes a while and exposes the ship. Anyone can, but it takes
//! another ship than the owner's longer. Nobody can pack up the arena's. A packed machine is the item it was set up from
//! again, as good as new: a hold counts its items by kind, so damage isn't kept.

use avian2d::prelude::*;
use bevy::{
    ecs::{
        entity::{EntityHashSet, MapEntities},
        system::SystemParam,
    },
    prelude::*,
};
use serde::{Deserialize, Serialize};

use crate::asteroid::Asteroid;
use crate::beam::TractorBeam;
use crate::clamp::Clamp;
use crate::depot::DepotConfig;
use crate::health::{Damage, Destroyed, Health};
use crate::hold::{Hold, HoldConfig, Thing};
use crate::input::ShipInput;
use crate::item::ItemKind;
use crate::light::{Exposure, LightConfig, LightSource};
use crate::match_loop::MatchState;
use crate::noise::NoiseKind;
use crate::rig::{RigConfig, RigKind};
use crate::sentry::{Sentry, SentryConfig};
use crate::ship::{Ship, ShipInactive, Turret};
use crate::slice::CrossSection;
use crate::synthesizer::{Synthesizer, SynthesizerConfig};
use crate::weld::{Weld, WeldJoint, WeldStrength, Welded, joint_load, weld_holds};
use crate::{SimRole, SimSet, SimTick, is_authoritative};

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct MachineConfig {
    /// How far (m) along its turret from its centre a ship can set a machine.
    pub reach: f32,
    /// How long (ticks) its owner's ship takes to pack a machine up.
    pub pack_ticks: u32,
    /// How long (ticks) any other ship takes.
    pub steal_ticks: u32,
    /// Its owner hears of the same trouble with a machine again only after it has been free of
    /// it this long (ticks).
    pub alarm_pause_ticks: u32,
    /// How hard one that floats brakes to hold itself still, against its speed (1/s) and up to
    /// this much (m/s²; rad/s² for its spin).
    pub station_keeping_rate: f32,
    pub station_keeping_acceleration: f32,
}

impl Default for MachineConfig {
    fn default() -> Self {
        Self {
            reach: 12.0,
            pack_ticks: 6 * 64,
            steal_ticks: 12 * 64,
            alarm_pause_ticks: 10 * 64,
            station_keeping_rate: 1.0,
            // A ship can still tow it, slowly.
            station_keeping_acceleration: 0.3,
        }
    }
}

/// The body of a kind of machine, in that kind's own config.
#[derive(Reflect, Debug, Clone)]
pub struct MachineBody {
    pub half_size: Vec2,
    pub density: f32,
    pub max_health: f32,
    /// The radius (m) of the pool its work lights light while it works (a [`LightSource`]'s
    /// `pool_radius`).
    pub light_radius: f32,
    /// What pull tears it off its rock: a beam can, a hit can't.
    pub strength: WeldStrength,
}

/// The [`MachineBody`] of each kind of machine.
#[derive(SystemParam)]
pub struct MachineBodies<'w> {
    rigs: Res<'w, RigConfig>,
    depot: Res<'w, DepotConfig>,
    synthesizer: Res<'w, SynthesizerConfig>,
    sentry: Res<'w, SentryConfig>,
}

impl MachineBodies<'_> {
    pub fn of(&self, kind: MachineKind) -> &MachineBody {
        match kind {
            MachineKind::Rig(kind) => &self.rigs.of(kind).body,
            MachineKind::CanisterDepot => &self.depot.body,
            MachineKind::Synthesizer => &self.synthesizer.body,
            MachineKind::Sentry => &self.sentry.body,
        }
    }
}

#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MachineKind {
    Rig(RigKind),
    CanisterDepot,
    Synthesizer,
    Sentry,
}

impl MachineKind {
    /// The item it is set up from, and packed up into.
    pub fn item(self) -> ItemKind {
        match self {
            MachineKind::Rig(kind) => kind.item(),
            MachineKind::CanisterDepot => ItemKind::CanisterDepot,
            MachineKind::Synthesizer => ItemKind::Synthesizer,
            MachineKind::Sentry => ItemKind::SentryKit,
        }
    }

    /// The sound of its work, if that is a steady one.
    fn working_noise(self) -> Option<NoiseKind> {
        match self {
            MachineKind::Rig(_) => Some(NoiseKind::Drill),
            MachineKind::CanisterDepot => Some(NoiseKind::Winches),
            MachineKind::Synthesizer => Some(NoiseKind::Synthesis),
            MachineKind::Sentry => None,
        }
    }

    /// Whether it works only on a rock. What doesn't works on where it floats when it is torn
    /// off one.
    fn needs_rock(self) -> bool {
        match self {
            MachineKind::Rig(_) | MachineKind::CanisterDepot | MachineKind::Sentry => true,
            MachineKind::Synthesizer => false,
        }
    }
}

/// Whose a machine is.
#[derive(Reflect, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Owner {
    /// Nobody's: a hazard.
    Arena,
    /// The `Name` of the ship that set it up, unique in its match. Not its entity: a client
    /// doesn't have ships it can't see, and a ship whose player left is gone.
    Ship(Name),
}

impl Owner {
    pub fn is(&self, ship: &Name) -> bool {
        self.ship() == Some(ship)
    }

    pub fn ship(&self) -> Option<&Name> {
        match self {
            Owner::Arena => None,
            Owner::Ship(name) => Some(name),
        }
    }
}

/// Something at work on its own, on a rock or in free space.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[component(map_entities)]
#[require(crate::light::Observable, RecentAlarms, DespawnOnExit<MatchState> = DespawnOnExit(MatchState::Running))]
pub struct Machine {
    pub kind: MachineKind,
    pub owner: Owner,
    pub state: MachineState,
}

#[derive(Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum MachineState {
    /// Welded onto its rock and working. `strain_ticks` counts the ticks in a row the weld
    /// has been pulled harder than it holds.
    OnRock { weld: Weld, strain_ticks: u32 },
    /// Working in free space, where it holds itself still (`hold_station`).
    /// Only for kinds that need no rock.
    Floating,
    /// Torn off its rock, or the rock broke up: it works no more.
    Loose,
}

impl Machine {
    /// The rock it works on, if it stands on one.
    pub fn rock(&self) -> Option<Entity> {
        self.weld().map(|weld| weld.base)
    }

    /// The steady noise it makes right now, if any. `synthesizer` is its own, if it is one.
    pub fn noise(&self, synthesizer: Option<&Synthesizer>) -> Option<NoiseKind> {
        self.kind
            .working_noise()
            .filter(|_| makes_itself_known(self, synthesizer))
    }

    pub fn is_working(&self) -> bool {
        match self.state {
            MachineState::OnRock { .. } | MachineState::Floating => true,
            MachineState::Loose => false,
        }
    }
}

impl Welded for Machine {
    fn weld(&self) -> Option<&Weld> {
        match &self.state {
            MachineState::OnRock { weld, .. } => Some(weld),
            MachineState::Floating | MachineState::Loose => None,
        }
    }
}

impl MapEntities for Machine {
    fn map_entities<M: EntityMapper>(&mut self, mapper: &mut M) {
        match &mut self.state {
            MachineState::OnRock { weld, .. } => weld.map_entities(mapper),
            MachineState::Floating | MachineState::Loose => {}
        }
    }
}

/// Where on a rock a machine is set: a point on its surface and the outward normal there, both
/// in world space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MachineSpot {
    pub rock: Entity,
    pub surface: Vec2,
    pub normal: Vec2,
}

impl MachineSpot {
    /// How a machine stands on it: on the surface, bottom (-Y) towards the rock.
    pub fn standing_pose(&self, body: &MachineBody) -> Isometry2d {
        Isometry2d::new(
            self.surface + self.normal * (body.half_size.y + 0.05),
            Rot2::radians(Vec2::Y.angle_to(self.normal)),
        )
    }
}

/// Where a machine is set up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MachineSite {
    /// `rock_pose` is where the rock is.
    OnRock {
        spot: MachineSpot,
        rock_pose: Isometry2d,
    },
    /// Its pose in free space. Only for kinds that need no rock.
    InSpace(Isometry2d),
}

impl MachineSite {
    pub fn pose(&self, body: &MachineBody) -> Isometry2d {
        match self {
            MachineSite::OnRock { spot, .. } => spot.standing_pose(body),
            MachineSite::InSpace(pose) => *pose,
        }
    }
}

impl MachineConfig {
    /// Where the turret of `ship`, at `position`, points at a rock within reach.
    pub fn rock_in_reach(
        &self,
        spatial: &SpatialQuery,
        ship: Entity,
        position: Vec2,
        turret: &Turret,
        is_rock: impl Fn(Entity) -> bool,
    ) -> Option<MachineSpot> {
        let direction = Dir2::new(turret.direction()).unwrap_or(Dir2::Y);
        let filter = SpatialQueryFilter::from_excluded_entities([ship]);
        let hit = spatial.cast_ray(position, direction, self.reach, true, &filter)?;
        is_rock(hit.entity).then(|| MachineSpot {
            rock: hit.entity,
            surface: position + *direction * hit.distance,
            normal: hit.normal,
        })
    }
}

/// Physics of a machine. Network clients add this to replicated machines.
pub fn machine_physics(body: &MachineBody) -> impl Bundle + use<> {
    (
        RigidBody::Dynamic,
        Collider::rectangle(body.half_size.x * 2.0, body.half_size.y * 2.0),
        ColliderDensity(body.density),
    )
}

/// A `kind` of machine of `owner`, at work at `site`.
pub(crate) fn machine_bundle(
    kind: MachineKind,
    owner: Owner,
    body: &MachineBody,
    site: MachineSite,
) -> impl Bundle + use<> {
    let pose = site.pose(body);
    let state = match site {
        MachineSite::OnRock { spot, rock_pose } => MachineState::OnRock {
            weld: Weld::new(spot.rock, rock_pose, pose),
            strain_ticks: 0,
        },
        MachineSite::InSpace(_) => MachineState::Floating,
    };
    (
        Machine { kind, owner, state },
        machine_physics(body),
        Health::new(body.max_health),
        Position(pose.translation),
        Rotation::from(pose.rotation),
        Transform::from_translation(pose.translation.extend(0.0))
            .with_rotation(Quat::from_rotation_z(pose.rotation.as_radians())),
    )
}

/// Whether a machine is loud and lit: as long as it works, but a synthesizer only while its core
/// does.
pub fn makes_itself_known(machine: &Machine, synthesizer: Option<&Synthesizer>) -> bool {
    machine.is_working() && synthesizer.is_none_or(Synthesizer::is_making)
}

/// Whether a ship packs up the machine on its beam.
#[derive(Component, Reflect, Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[component(map_entities)]
pub enum Packing {
    #[default]
    Idle,
    /// `machine` is in the hold at `done_tick`.
    Working { machine: Entity, done_tick: u64 },
}

impl MapEntities for Packing {
    fn map_entities<M: EntityMapper>(&mut self, mapper: &mut M) {
        match self {
            Packing::Working { machine, .. } => *machine = mapper.get_mapped(*machine),
            Packing::Idle => {}
        }
    }
}

impl MachineConfig {
    /// How long (ticks) the ship named `ship` takes to pack `machine` up.
    pub fn ticks_to_pack(&self, machine: &Machine, ship: &Name) -> u32 {
        if machine.owner.is(ship) {
            self.pack_ticks
        } else {
            self.steal_ticks
        }
    }
}

/// Why holding the attach button packs nothing up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackRefusal {
    /// Nor does it count if it is the arena's.
    NoMachineOnBeam,
    /// The hold hasn't enough room for this kind of machine.
    NoRoom(MachineKind),
    /// There are still substances in the synthesizer: what it holds has to be taken out first.
    SynthesizerNotEmpty,
}

/// The machine a ship packs up while it holds the attach button, or why it can't. A client
/// tells its player by this, too. A hold that isn't known counts as one with room.
pub fn machine_to_pack<'a>(
    beam: &TractorBeam,
    hold: Option<&Hold>,
    hold_config: &HoldConfig,
    machine_of: impl FnOnce(Entity) -> Option<(&'a Machine, Option<&'a Synthesizer>)>,
) -> Result<(Entity, &'a Machine), PackRefusal> {
    let (entity, (machine, synthesizer)) = beam
        .target()
        .and_then(|target| Some((target, machine_of(target)?)))
        .filter(|(_, (machine, _))| machine.owner != Owner::Arena)
        .ok_or(PackRefusal::NoMachineOnBeam)?;
    if synthesizer.is_some_and(|synthesizer| !synthesizer.contents().is_empty()) {
        Err(PackRefusal::SynthesizerNotEmpty)
    } else if hold.is_none_or(|hold| hold.fits(Thing::Item(machine.kind.item()), hold_config)) {
        Ok((entity, machine))
    } else {
        Err(PackRefusal::NoRoom(machine.kind))
    }
}

/// Trouble with a machine, for its owner. Written by the authority; the server passes it on to
/// the owner's client, wherever their ship is.
#[derive(Message, Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MachineAlarm {
    /// The ship whose machine it is.
    pub owner: Name,
    pub kind: MachineKind,
    pub trouble: MachineTrouble,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MachineTrouble {
    /// Someone else hit it.
    UnderFire,
    /// Another ship began to pack it up.
    BeingStolen,
    /// Another ship has packed it up.
    Stolen,
    Destroyed,
}

/// Until when a machine's owner isn't told again of trouble that goes on. Only the authority
/// keeps it.
#[derive(Component, Debug, Default, Clone, Copy, PartialEq)]
pub(crate) struct RecentAlarms {
    under_fire_until: u64,
    being_stolen_until: u64,
}

/// `machine` was just packed up, and is about to be despawned. Only on the authority.
#[derive(Message, Debug, Clone, Copy)]
pub(crate) struct PackedUp {
    pub machine: Entity,
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<MachineConfig>()
        .register_type::<Machine>()
        .register_type::<Packing>()
        .init_resource::<MachineConfig>()
        .add_message::<MachineAlarm>()
        .add_message::<PackedUp>()
        .add_systems(
            FixedUpdate,
            (
                (
                    pack_machines,
                    // What a machine has to leave behind goes in between.
                    despawn_packed_machines.run_if(is_authoritative),
                )
                    .chain()
                    .in_set(SimSet::Beams)
                    .after(crate::salvage::reveal_hatch_contents),
                warn_owners
                    .in_set(SimSet::Destruction)
                    // Blasts do their damage in the next tick.
                    .before(crate::explosion::apply_blasts)
                    .run_if(is_authoritative),
                (release_machines, light_machines, hold_station)
                    .chain()
                    .in_set(SimSet::Gameplay)
                    .before(crate::arena::soft_boundary),
            ),
        );
}

/// A machine pulled too hard for too long, or whose rock is gone or chipped away under it,
/// comes loose, or floats on at work if it needs no rock.
pub(crate) fn release_machines(
    bodies: MachineBodies,
    joints: Query<&JointForces>,
    rocks: Query<&CrossSection, With<Asteroid>>,
    mut machines: Query<(&mut Machine, Option<&WeldJoint>)>,
) {
    for (mut machine, joint) in &mut machines {
        let MachineState::OnRock {
            weld,
            mut strain_ticks,
        } = machine.state
        else {
            continue;
        };
        let body = bodies.of(machine.kind);
        let holds = weld_holds(
            &weld,
            &mut strain_ticks,
            body.strength,
            body.half_size.y,
            joint_load(joint, &joints),
            &rocks,
        );
        let state = if holds {
            MachineState::OnRock { weld, strain_ticks }
        } else if machine.kind.needs_rock() {
            MachineState::Loose
        } else {
            MachineState::Floating
        };
        // Marked changed, and so sent, only when it is.
        if machine.state != state {
            machine.state = state;
        }
    }
}

/// Machines that float brake until they are still. Predicted.
pub(crate) fn hold_station(config: Res<MachineConfig>, mut machines: Query<(&Machine, Forces)>) {
    for (machine, mut forces) in &mut machines {
        match machine.state {
            MachineState::Floating => {}
            MachineState::OnRock { .. } | MachineState::Loose => continue,
        }
        let limit = config.station_keeping_acceleration;
        let braking = -forces.linear_velocity() * config.station_keeping_rate;
        let spin_braking = -forces.angular_velocity() * config.station_keeping_rate;
        forces.apply_linear_acceleration(braking.clamp_length_max(limit));
        forces.apply_angular_acceleration(spin_braking.clamp(-limit, limit));
    }
}

/// Machines at work carry their work lights as a [`LightSource`]; loose ones are dark, and so is a
/// synthesizer that makes nothing. A sentry's is its searchlight
/// ([`crate::sentry::point_searchlights`]).
fn light_machines(
    mut commands: Commands,
    bodies: MachineBodies,
    machines: Query<(Entity, &Machine, Option<&Synthesizer>, Has<LightSource>), Without<Sentry>>,
) {
    for (entity, machine, synthesizer, lit) in &machines {
        match (makes_itself_known(machine, synthesizer), lit) {
            (true, false) => {
                commands.entity(entity).insert(LightSource {
                    pool_radius: bodies.of(machine.kind).light_radius,
                    cone_direction: Vec2::Y,
                    cone_range: 0.0,
                    cone_half_angle: 0.0,
                });
            }
            (false, true) => {
                commands.entity(entity).remove::<LightSource>();
            }
            (true, true) | (false, false) => {}
        }
    }
}

/// While a ship holds the attach button with a machine on its beam that fits into its hold, it
/// packs it up. Letting go of either starts over. Predicted, but only the authority puts the
/// machine into the hold: until it has, a client's stays at the end of its way.
#[allow(clippy::type_complexity)]
pub(crate) fn pack_machines(
    tick: Res<SimTick>,
    role: Res<SimRole>,
    config: Res<MachineConfig>,
    hold_config: Res<HoldConfig>,
    light: Res<LightConfig>,
    mut machines: Query<(&Machine, Option<&Synthesizer>, &mut RecentAlarms)>,
    mut ships: Query<
        (
            &Name,
            &ShipInput,
            &TractorBeam,
            &Clamp,
            Option<&mut Hold>,
            &mut Packing,
            &mut Exposure,
            Has<ShipInactive>,
        ),
        With<Ship>,
    >,
    mut packed_up: MessageWriter<PackedUp>,
    mut alarms: MessageWriter<MachineAlarm>,
) {
    // Two ships may be done with the same machine in the same tick: the first gets it.
    let mut gone = EntityHashSet::default();
    for (name, input, beam, clamp, hold, mut packing, mut exposure, inactive) in &mut ships {
        // Not with a rock in its arms.
        let asks = input.attach && !inactive && *clamp == Clamp::Open;
        let to_pack = asks
            .then(|| {
                machine_to_pack(beam, hold.as_deref(), &hold_config, |entity| {
                    let (machine, synthesizer, _) = machines.get(entity).ok()?;
                    Some((machine, synthesizer))
                })
            })
            .and_then(Result::ok)
            .filter(|(entity, _)| !gone.contains(entity));
        let Some((entity, machine)) = to_pack else {
            packing.set_if_neq(Packing::Idle);
            continue;
        };
        // `None` when the owner does it: that is no trouble.
        let alarm = |trouble| {
            let owner = machine.owner.ship().filter(|owner| *owner != name)?;
            Some(MachineAlarm {
                owner: owner.clone(),
                kind: machine.kind,
                trouble,
            })
        };
        // Packing a machine up is loud.
        exposure.until_tick = exposure
            .until_tick
            .max(tick.0 + light.exposure_ticks as u64);
        let done_tick = match *packing {
            Packing::Working {
                machine: before,
                done_tick,
            } if before == entity => done_tick,
            Packing::Working { .. } | Packing::Idle => {
                let done_tick = tick.0 + config.ticks_to_pack(machine, name) as u64;
                *packing = Packing::Working {
                    machine: entity,
                    done_tick,
                };
                done_tick
            }
        };
        if !role.is_authoritative() {
            continue;
        }
        if tick.0 >= done_tick {
            if let Some(mut hold) = hold {
                hold.add(Thing::Item(machine.kind.item()), &hold_config);
            }
            packing.set_if_neq(Packing::Idle);
            gone.insert(entity);
            packed_up.write(PackedUp { machine: entity });
            alarms.write_batch(alarm(MachineTrouble::Stolen));
        } else if let Some(being_stolen) = alarm(MachineTrouble::BeingStolen)
            && let Ok((.., mut recent)) = machines.get_mut(entity)
            && is_news(&mut recent.being_stolen_until, *tick, &config)
        {
            alarms.write(being_stolen);
        }
    }
}

/// Whether trouble at `tick` is new, going by until when it was old (`until_tick`), which
/// this puts off.
fn is_news(until_tick: &mut u64, tick: SimTick, config: &MachineConfig) -> bool {
    let is_new = tick.0 >= *until_tick;
    *until_tick = tick.0 + config.alarm_pause_ticks as u64;
    is_new
}

pub(crate) fn despawn_packed_machines(
    mut commands: Commands,
    mut packed_up: MessageReader<PackedUp>,
) {
    for PackedUp { machine } in packed_up.read() {
        commands.entity(*machine).despawn();
    }
}

/// Tells owners that their machines are shot at by someone else, or destroyed by anything.
pub(crate) fn warn_owners(
    tick: Res<SimTick>,
    config: Res<MachineConfig>,
    mut damage: MessageReader<Damage>,
    mut destroyed: MessageReader<Destroyed>,
    ships: Query<&Name, With<Ship>>,
    mut machines: Query<(&Machine, &mut RecentAlarms)>,
    mut alarms: MessageWriter<MachineAlarm>,
) {
    let mut lost = EntityHashSet::default();
    for event in destroyed.read() {
        if let Ok((machine, _)) = machines.get(event.entity)
            && let Some(owner) = machine.owner.ship()
            && lost.insert(event.entity)
        {
            alarms.write(MachineAlarm {
                owner: owner.clone(),
                kind: machine.kind,
                trouble: MachineTrouble::Destroyed,
            });
        }
    }
    for hit in damage.read() {
        // Without a source it is the arena's doing.
        let Some(source) = hit.source.filter(|_| !lost.contains(&hit.target)) else {
            continue;
        };
        let Ok((machine, mut recent)) = machines.get_mut(hit.target) else {
            continue;
        };
        let Some(owner) = machine.owner.ship() else {
            continue;
        };
        let by_owner = ships.get(source).is_ok_and(|name| name == owner);
        if !by_owner && is_news(&mut recent.under_fire_until, *tick, &config) {
            alarms.write(MachineAlarm {
                owner: owner.clone(),
                kind: machine.kind,
                trouble: MachineTrouble::UnderFire,
            });
        }
    }
}
