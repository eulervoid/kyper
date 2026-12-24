//! Canister moorings: what a canister depot ([`crate::depot`]) and a synthesizer
//! ([`crate::synthesizer`]) have in common. A machine with [`Moorings`] has [`BERTHS`] berths
//! along its flanks and collectors that fill them with the canisters of its owner's machines.
//!
//! - **Collectors** are [`Tug`]s ([`crate::tug`]). They fetch canisters its owner's machines
//!   pushed out within [`Moorings::collect_range`], not anyone else's ([`Custody`]), and wait on
//!   perches off its tip in between.
//! - **Mooring:** once a collector has one close to a free berth it lets go, and the machine
//!   draws the canister in ([`Custody::DrawnIn`]) and moors it ([`Custody::Moored`]): from
//!   then on it is carried along, without a joint that would pull at the machine's weld.
//! - **Letting go:** a moored canister is a body like any other. The beam of any ship frees it,
//!   and so does a transport that collects canisters close by. All of them come off when the
//!   machine is packed up, destroyed or works no more.
//!
//! The authority moors; letting go is predicted.

use std::f32::consts::FRAC_PI_2;

use avian2d::prelude::*;
use bevy::{
    ecs::{entity::EntityHashSet, system::SystemParam},
    prelude::*,
};

use crate::asteroid::Asteroid;
use crate::beam::TractorBeam;
use crate::canister::{Canister, CanisterConfig, Custody};
use crate::collision::CollisionLayer;
use crate::depot::DepotConfig;
use crate::machine::{Machine, MachineBody, MachineKind, MachineState, PackedUp};
use crate::obstacle::IsObstacle;
use crate::ship::Ship;
use crate::synthesizer::SynthesizerConfig;
use crate::tug::{Tug, TugConfig, TugKind, TugTask, tug_bundle};
use crate::weld::Weld;
use crate::{SimRole, SimSet, SimTick, is_authoritative};

/// How many canisters a machine moors: half on either flank, in pairs from its bottom up.
pub const BERTHS: u8 = 8;

/// The berths and collectors of a kind of machine, in that kind's own config. Its frame has +Y
/// pointing from its bottom to its tip.
#[derive(Reflect, Debug, Clone)]
pub struct Moorings {
    pub intake: Intake,
    pub collectors: u8,
    /// Its collectors fetch canisters within this distance (m).
    pub collect_range: f32,
    /// Where a berth holds its canister's centre: this far (m) out from the machine's middle, the
    /// first pair this far along it from its centre, each next one `berth_spacing` further.
    pub berth_offset: f32,
    pub first_berth: f32,
    pub berth_spacing: f32,
    /// How far (m) from the machine's centre the first pair of collectors waits.
    pub first_perch: f32,
    /// It takes a canister over from its collector this close (m) to the berth, and draws it in
    /// at up to `draw_speed` (m/s) and `draw_acceleration` (m/s²), turning it at up to
    /// `draw_turn_rate` (rad/s).
    pub draw_range: f32,
    pub draw_speed: f32,
    pub draw_acceleration: f32,
    pub draw_turn_rate: f32,
    /// It lets a canister go that isn't in its berth after this long (ticks).
    pub draw_ticks: u32,
}

/// Which berths take in the canisters that are brought.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Intake {
    BothFlanks,
    /// The machine puts out its own on the right one.
    LeftFlank,
}

impl Moorings {
    /// `-1` for the berths on the left (-X) flank, `1` for the right.
    fn berth_side(berth: u8) -> f32 {
        if berth.is_multiple_of(2) { -1.0 } else { 1.0 }
    }

    /// The flanks (`-1` left, `1` right) with nothing in their top berth, next to the tip, if
    /// the berths in `taken` have a canister.
    pub(crate) fn flanks_clear_at_the_top(taken: &[u8]) -> impl Iterator<Item = f32> + '_ {
        [BERTHS - 2, BERTHS - 1]
            .into_iter()
            .filter(|berth| !taken.contains(berth))
            .map(Self::berth_side)
    }

    /// Whether canisters that are brought go into `berth`.
    pub fn takes_in(&self, berth: u8) -> bool {
        match self.intake {
            Intake::BothFlanks => true,
            Intake::LeftFlank => Self::berth_side(berth) < 0.0,
        }
    }

    /// The berths for canisters that are brought.
    pub fn intake_berths(&self) -> impl Iterator<Item = u8> + '_ {
        (0..BERTHS).filter(|&berth| self.takes_in(berth))
    }

    /// The berths the machine puts canisters of its own out in.
    pub fn output_berths(&self) -> impl Iterator<Item = u8> + '_ {
        (0..BERTHS).filter(|&berth| !self.takes_in(berth))
    }

    /// How a canister lies in `berth`, in the machine's frame: across, its tow ring outwards.
    pub fn berth_pose(&self, berth: u8) -> Isometry2d {
        let side = Self::berth_side(berth);
        let along = self.first_berth + self.berth_spacing * f32::from(berth / 2);
        Isometry2d::new(
            Vec2::new(side * self.berth_offset, along),
            Rot2::radians(-side * FRAC_PI_2),
        )
    }

    /// Where a collector tows a canister for `berth` that is at `canister`, all in the machine's
    /// frame: well out from the berth and off the rock, or first round the tip if the canister
    /// is on the other flank, so it doesn't swing into the machine.
    pub(crate) fn delivery_point(&self, berth: u8, canister: Vec2) -> Vec2 {
        let berth = self.berth_pose(berth).translation;
        let along = if canister.x * berth.x < 0.0 {
            self.first_perch + 3.7
        } else {
            berth.y.max(0.6)
        };
        Vec2::new(berth.x + berth.x.signum() * 2.7, along)
    }

    /// Whether a canister at `at` (in the machine's frame) can be drawn straight into `berth`:
    /// close enough, and beside the machine, not above or behind it.
    pub(crate) fn can_draw_in(&self, berth: u8, at: Vec2) -> bool {
        let berth_at = self.berth_pose(berth).translation;
        let is_beside = at.x * berth_at.x.signum() >= berth_at.x.abs();
        is_beside && at.distance(berth_at) <= self.draw_range
    }

    /// Where a collector waits, in the machine's frame: in pairs off the tip, with a gap between
    /// them, so a beam gets at the machine to pack it up when every berth is full.
    pub fn perch(&self, perch: u8) -> Vec2 {
        let side = if perch.is_multiple_of(2) { -1.0 } else { 1.0 };
        let row = f32::from(perch / 2);
        Vec2::new(side * 1.3, self.first_perch + row * 1.3)
    }

    /// The room it takes with every berth full and its collectors in, in its frame, but for its
    /// foot, which stands on the rock if there is one.
    fn footprint(&self, canister: &CanisterConfig) -> Rect {
        let half_width = self.berth_offset + canister.half_size.y;
        Rect::new(
            -half_width,
            self.first_berth - canister.half_size.x,
            half_width,
            self.perch(self.collectors.saturating_sub(1)).y + 0.6,
        )
    }
}

/// The [`Moorings`] of each kind of machine that has any.
#[derive(SystemParam)]
pub struct MooringsByKind<'w> {
    depot: Res<'w, DepotConfig>,
    synthesizer: Res<'w, SynthesizerConfig>,
}

impl MooringsByKind<'_> {
    pub fn of(&self, kind: MachineKind) -> Option<&Moorings> {
        match kind {
            MachineKind::CanisterDepot => Some(&self.depot.moorings),
            MachineKind::Synthesizer => Some(&self.synthesizer.moorings),
            MachineKind::Rig(_) | MachineKind::Sentry => None,
        }
    }
}

/// Finds out whether there is room for a machine with moorings.
#[derive(SystemParam)]
pub(crate) struct MooringRoom<'w, 's> {
    canister_config: Res<'w, CanisterConfig>,
    pub spatial: SpatialQuery<'w, 's>,
    #[expect(clippy::type_complexity)]
    in_the_way: Query<'w, 's, (), Or<(IsObstacle, With<Ship>, With<Machine>)>>,
}

impl MooringRoom<'_, '_> {
    /// Whether the machine at `pose` would have room for its canisters and collectors, among the
    /// bodies in `filter`.
    pub fn is_free(
        &self,
        moorings: &Moorings,
        pose: Isometry2d,
        filter: &SpatialQueryFilter,
    ) -> bool {
        self.is_clear(pose, moorings.footprint(&self.canister_config), filter)
    }

    /// Whether nothing solid is where its `body` would be.
    pub fn is_free_for_body(
        &self,
        body: &MachineBody,
        pose: Isometry2d,
        filter: &SpatialQueryFilter,
    ) -> bool {
        self.is_clear(
            pose,
            Rect::from_center_half_size(Vec2::ZERO, body.half_size),
            filter,
        )
    }

    fn is_clear(&self, pose: Isometry2d, room: Rect, filter: &SpatialQueryFilter) -> bool {
        !self
            .spatial
            .shape_intersections(
                &Collider::rectangle(room.width(), room.height()),
                pose * room.center(),
                pose.rotation.as_radians(),
                filter,
            )
            .into_iter()
            .any(|entity| self.in_the_way.contains(entity))
    }
}

/// A machine with moorings at work, as it is this tick.
pub(crate) struct MooringMachine<'a> {
    pub moorings: &'a Moorings,
    pub pose: Isometry2d,
    /// What carries its canisters along: the rock it stands on, or itself if it floats.
    pub carrier: Entity,
    linear_velocity: Vec2,
    /// rad/s.
    angular_velocity: f32,
}

impl MooringMachine<'_> {
    /// How fast (m/s) the point `at` moves with it.
    pub fn velocity_at(&self, at: Vec2) -> Vec2 {
        self.linear_velocity + self.angular_velocity * (at - self.pose.translation).perp()
    }
}

/// The machines with moorings at work.
#[derive(SystemParam)]
pub(crate) struct MooringMachines<'w, 's> {
    moorings: MooringsByKind<'w>,
    #[expect(clippy::type_complexity)]
    machines: Query<
        'w,
        's,
        (
            &'static Machine,
            &'static Position,
            &'static Rotation,
            &'static LinearVelocity,
            &'static AngularVelocity,
        ),
        (Without<Tug>, Without<Canister>),
    >,
}

impl MooringMachines<'_, '_> {
    /// The machine `entity`, if it has moorings and is at work.
    pub fn get(&self, entity: Entity) -> Option<MooringMachine<'_>> {
        let (machine, position, rotation, linear_velocity, angular_velocity) =
            self.machines.get(entity).ok()?;
        Some(MooringMachine {
            moorings: self.moorings.of(machine.kind)?,
            pose: Isometry2d::new(position.0, Rot2::from(*rotation)),
            carrier: carrier(entity, machine)?,
            linear_velocity: linear_velocity.0,
            angular_velocity: angular_velocity.0,
        })
    }

    /// The free berth of `machine` for a canister that is brought and is at `canister`: on its
    /// side of the machine if there is one, the nearest there.
    pub fn free_berth<'a>(
        &self,
        machine: Entity,
        canister: Vec2,
        canisters: impl IntoIterator<Item = &'a Canister>,
    ) -> Option<u8> {
        let mooring = self.get(machine)?;
        let at = mooring.pose.inverse() * canister;
        let taken = berths_taken(machine, canisters);
        mooring
            .moorings
            .intake_berths()
            .filter(|berth| !taken.contains(berth))
            .min_by(|&a, &b| {
                let distance =
                    |berth: u8| mooring.moorings.berth_pose(berth).translation.distance(at);
                let is_across = |berth: u8| Moorings::berth_side(berth) * at.x < 0.0;
                is_across(a)
                    .cmp(&is_across(b))
                    .then(distance(a).total_cmp(&distance(b)))
            })
    }
}

/// What carries the canisters moored at `machine`, which is `entity`, while it is at work.
fn carrier(entity: Entity, machine: &Machine) -> Option<Entity> {
    match machine.state {
        MachineState::OnRock { weld, .. } => Some(weld.base),
        MachineState::Floating => Some(entity),
        MachineState::Loose => None,
    }
}

/// The berths of `machine` that have a canister, or one on its way in.
pub(crate) fn berths_taken<'a>(
    machine: Entity,
    canisters: impl IntoIterator<Item = &'a Canister>,
) -> Vec<u8> {
    canisters
        .into_iter()
        .filter_map(|canister| canister.custody.berth())
        .filter_map(|(berthed_at, berth)| (berthed_at == machine).then_some(berth))
        .collect()
}

impl MooringMachine<'_> {
    /// How a canister of `owner`'s is moored in `berth` of this machine, which is `machine`,
    /// and where that is. `carrier_pose` is where what carries it along is.
    pub fn moored(
        &self,
        machine: Entity,
        owner: Name,
        berth: u8,
        carrier_pose: Isometry2d,
    ) -> (Custody, Isometry2d) {
        let at = self.pose * self.moorings.berth_pose(berth);
        let weld = Weld::new(self.carrier, carrier_pose, at);
        (
            Custody::Moored {
                owner,
                machine,
                berth,
                weld,
            },
            at,
        )
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.add_systems(
        FixedUpdate,
        (
            pack_collectors
                .in_set(SimSet::Beams)
                .after(crate::machine::pack_machines)
                .before(crate::machine::despawn_packed_machines)
                .run_if(is_authoritative),
            (
                let_canisters_go,
                take_over_canisters.run_if(is_authoritative),
                draw_canisters_in,
            )
                .chain()
                .in_set(SimSet::Gameplay)
                .after(crate::machine::hold_station)
                .after(crate::rig::push_out_canisters)
                .before(crate::canister_mount::mount_reeled_canisters)
                .before(crate::arena::soft_boundary),
            (carry_moored_canisters, set_collision_layers).after(SimSet::Gameplay),
        ),
    );
}

/// Spawns the collectors of `machine`, which has `moorings` and stands at `pose`, on their
/// perches.
pub(crate) fn spawn_collectors(
    commands: &mut Commands,
    tug_config: &TugConfig,
    moorings: &Moorings,
    machine: Entity,
    pose: Isometry2d,
) {
    for perch in 0..moorings.collectors {
        commands.spawn(tug_bundle(
            tug_config,
            TugKind::MachineCollector { perch },
            machine,
            pose * moorings.perch(perch),
        ));
    }
}

/// The collectors of a machine that is packed up go with it.
fn pack_collectors(
    mut commands: Commands,
    mut packed_up: MessageReader<PackedUp>,
    tugs: Query<(Entity, &Tug)>,
) {
    for event in packed_up.read() {
        for (entity, _) in tugs.iter().filter(|(_, tug)| tug.home == event.machine) {
            commands.entity(entity).despawn();
        }
    }
}

/// A canister comes off its machine when any beam but its collectors' takes it, or the machine
/// works no more or comes off the rock that carried the canister along. A ship other than the owner's that has it on its beam takes it for good: it
/// is nobody's from then on.
fn let_canisters_go(
    role: Res<SimRole>,
    machines: Query<&Machine>,
    holders: Query<(&TractorBeam, Option<&Name>, Has<Ship>, Option<&Tug>)>,
    mut canisters: Query<(Entity, &mut Canister)>,
) {
    for (beam, name, is_ship, tug) in &holders {
        let Some((_, mut canister)) = beam
            .target()
            .and_then(|target| canisters.get_mut(target).ok())
        else {
            continue;
        };
        let Some(owner) = canister.custody.owner() else {
            continue;
        };
        let is_own_collector = tug.is_some_and(|tug| {
            matches!(tug.kind, TugKind::MachineCollector { .. })
                && canister
                    .custody
                    .berth()
                    .is_none_or(|(machine, _)| machine == tug.home)
        });
        if is_ship && name != Some(owner) {
            canister.custody = Custody::Unowned;
        } else if canister.custody.berth().is_some() && !is_own_collector {
            canister.custody = canister.custody.cast_off();
        }
    }
    for (_, mut canister) in &mut canisters {
        let Some((entity, _)) = canister.custody.berth() else {
            continue;
        };
        let keeps = match machines.get(entity) {
            Ok(machine) => {
                let carrier = carrier(entity, machine);
                carrier.is_some()
                    && canister
                        .weld()
                        .is_none_or(|weld| Some(weld.base) == carrier)
            }
            // A client isn't sent every machine whose canisters it sees.
            Err(_) => !role.is_authoritative(),
        };
        if !keeps {
            canister.custody = canister.custody.cast_off();
        }
    }
}

/// A collector that has its load close to a free berth, on that side of the machine, lets go of
/// it and the machine takes over.
fn take_over_canisters(
    tick: Res<SimTick>,
    machines: MooringMachines,
    mut tugs: Query<(&mut Tug, &TractorBeam)>,
    mut canisters: Query<(&mut Canister, &Position)>,
) {
    for (mut tug, beam) in &mut tugs {
        let (TugKind::MachineCollector { .. }, Some(load)) = (tug.kind, tug.task.load()) else {
            continue;
        };
        if beam.target() != Some(load) {
            continue;
        }
        let Some(mooring) = machines.get(tug.home) else {
            continue;
        };
        let Ok(at) = canisters.get(load).map(|(_, position)| position.0) else {
            continue;
        };
        let all = canisters.iter().map(|(canister, _)| canister);
        let Some(berth) = machines.free_berth(tug.home, at, all) else {
            continue;
        };
        if !mooring
            .moorings
            .can_draw_in(berth, mooring.pose.inverse() * at)
        {
            continue;
        }
        if let Ok((mut canister, _)) = canisters.get_mut(load)
            && let Some(owner) = canister.custody.owner().cloned()
        {
            canister.custody = Custody::DrawnIn {
                owner,
                machine: tug.home,
                berth,
                until_tick: tick.0 + mooring.moorings.draw_ticks as u64,
            };
            tug.task = TugTask::Waiting;
        }
    }
}

/// Puts machines with moorings, the canisters they handle and all collectors on their
/// [`CollisionLayer`]s.
fn set_collision_layers(
    mut commands: Commands,
    mut towed: Local<EntityHashSet>,
    moorings: MooringsByKind,
    tugs: Query<(Entity, &Tug, &CollisionLayers)>,
    machines: Query<(Entity, &Machine, &CollisionLayers)>,
    canisters: Query<(Entity, &Canister, &CollisionLayers)>,
) {
    let mut set = |entity: Entity, layers: &CollisionLayers, wanted: CollisionLayers| {
        if *layers != wanted {
            commands.entity(entity).insert(wanted);
        }
    };
    towed.clear();
    for (entity, tug, layers) in &tugs {
        match tug.kind {
            TugKind::MachineCollector { .. } => {
                set(entity, layers, CollisionLayer::haul());
                towed.extend(tug.task.load());
            }
            TugKind::ShipCollector { .. } => set(entity, layers, CollisionLayer::ship_collector()),
            TugKind::Scavenger => {}
        }
    }
    for (entity, machine, layers) in &machines {
        if moorings.of(machine.kind).is_some() {
            set(entity, layers, CollisionLayer::haul());
        }
    }
    for (entity, canister, layers) in &canisters {
        let wanted = if canister.custody.berth().is_some() {
            CollisionLayer::berthed_canister()
        } else if towed.contains(&entity) {
            CollisionLayer::haul()
        } else {
            CollisionLayers::default()
        };
        set(entity, layers, wanted);
    }
}

/// Moored canisters go where what carries them goes: their machine's rock, or the machine if it
/// floats. They are kinematic for it: joints to one rock for eight of them shake each other loose.
#[expect(clippy::type_complexity)]
fn carry_moored_canisters(
    mut commands: Commands,
    carriers: Query<
        (&Position, &Rotation, &LinearVelocity, &AngularVelocity),
        (Or<(With<Asteroid>, With<Machine>)>, Without<Canister>),
    >,
    mut canisters: Query<(
        Entity,
        &Canister,
        &RigidBody,
        &mut Position,
        &mut Rotation,
        &mut LinearVelocity,
        &mut AngularVelocity,
    )>,
) {
    for (entity, canister, body, mut position, mut rotation, mut velocity, mut spin) in
        &mut canisters
    {
        let wanted_body = match canister.weld() {
            Some(_) => RigidBody::Kinematic,
            None => RigidBody::Dynamic,
        };
        if *body != wanted_body {
            commands.entity(entity).insert(wanted_body);
        }
        let Some(weld) = canister.weld() else {
            continue;
        };
        let Ok((carrier_position, carrier_rotation, carrier_velocity, carrier_spin)) =
            carriers.get(weld.base)
        else {
            continue;
        };
        let carrier_pose = Isometry2d::new(carrier_position.0, Rot2::from(*carrier_rotation));
        let pose = weld.pose_on(carrier_pose);
        position.0 = pose.translation;
        *rotation = Rotation::from(pose.rotation);
        let offset = pose.translation - carrier_position.0;
        velocity.0 = carrier_velocity.0 + carrier_spin.0 * offset.perp();
        spin.0 = carrier_spin.0;
    }
}

/// Canisters on their way into a berth: first in line with it and turned to fit, then straight
/// in, clear of their neighbours. The authority moors them once they are there, or lets them
/// go if it takes too long.
#[expect(clippy::type_complexity)]
pub(crate) fn draw_canisters_in(
    tick: Res<SimTick>,
    role: Res<SimRole>,
    machines: MooringMachines,
    carriers: Query<
        (&Position, &Rotation),
        (Or<(With<Asteroid>, With<Machine>)>, Without<Canister>),
    >,
    mut canisters: Query<(&mut Canister, Forces)>,
) {
    /// How far off (m, rad) its line into the berth a canister may be to go in, and to be
    /// moored.
    const IN_LINE: f32 = 0.12;
    const IN_BERTH: f32 = 0.06;
    for (mut canister, mut forces) in &mut canisters {
        let Custody::DrawnIn {
            ref owner,
            machine,
            berth,
            until_tick,
        } = canister.custody
        else {
            continue;
        };
        let owner = owner.clone();
        let Some(mooring) = machines.get(machine) else {
            continue;
        };
        if tick.0 >= until_tick && role.is_authoritative() {
            canister.custody = Custody::PushedOut { owner };
            continue;
        }
        let moorings = mooring.moorings;
        let berth_pose = moorings.berth_pose(berth);
        let at = mooring.pose.inverse() * forces.position();
        let turn = forces
            .rotation()
            .angle_to(mooring.pose.rotation * berth_pose.rotation);
        let off = berth_pose.translation - at;
        if role.is_authoritative()
            && off.length() < IN_BERTH
            && turn.abs() < IN_BERTH
            && let Ok((position, rotation)) = carriers.get(mooring.carrier)
        {
            let carrier_pose = Isometry2d::new(position.0, Rot2::from(*rotation));
            (canister.custody, _) = mooring.moored(machine, owner, berth, carrier_pose);
            continue;
        }
        let in_line = off.y.abs() < IN_LINE && turn.abs() < IN_LINE;
        let target = if in_line || off.x.abs() < IN_LINE {
            berth_pose.translation
        } else {
            // Clear of a canister in the next berth, however it is turned.
            berth_pose.translation + Vec2::X * berth_pose.translation.x.signum() * 1.6
        };
        let wanted = mooring.velocity_at(forces.position())
            + mooring.pose.rotation * ((target - at) * 3.0).clamp_length_max(moorings.draw_speed);
        let change = wanted - forces.linear_velocity();
        forces.apply_linear_acceleration(
            (change * 10.0).clamp_length_max(moorings.draw_acceleration),
        );
        let wanted_spin = mooring.angular_velocity
            + (turn * 3.0).clamp(-moorings.draw_turn_rate, moorings.draw_turn_rate);
        let spin_change = wanted_spin - forces.angular_velocity();
        forces.apply_angular_acceleration((spin_change * 10.0).clamp(-10.0, 10.0));
    }
}
