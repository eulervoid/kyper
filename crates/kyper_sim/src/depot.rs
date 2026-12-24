//! Canister depots (`docs/PLAN.md` §6.4): one place for the canisters of a ship's rigs.
//!
//! A depot is an item. Used with the turret on any rock within reach, it is set up there as a
//! machine ([`crate::machine`]) if there is room ([`DepotGround::spot`]): a pylon standing on
//! the rock with [`BERTHS`] berths along its flanks and its collectors on perches at its tip.
//!
//! - **Collectors** are [`Tug`]s ([`crate::tug`]). They fetch the canisters its owner's
//!   machines pushed out within [`DepotConfig::collect_range`], not anyone else's
//!   ([`Custody`]).
//! - **Mooring:** once a collector has one close to a free berth it lets go, and the depot
//!   draws the canister in ([`Custody::DrawnIn`]) and moors it ([`Custody::Moored`]): from
//!   then on the depot's rock carries it along, so it doesn't pull at the depot's weld.
//! - **Letting go:** a moored canister is a body like any other. The beam of any ship frees it,
//!   and so does a transport that collects canisters close by. All of them come off when the
//!   depot is packed up, destroyed or torn off its rock.
//!
//! The authority sets depots up and moors; letting go is predicted.

use std::f32::consts::FRAC_PI_2;

use avian2d::prelude::*;
use bevy::{
    ecs::{entity::EntityHashSet, system::SystemParam},
    prelude::*,
};

use crate::asteroid::Asteroid;
use crate::beam::TractorBeam;
use crate::breakup::Breakable;
use crate::canister::{Canister, CanisterConfig, Custody};
use crate::collision::CollisionLayer;
use crate::health::Destroyed;
use crate::hold::Hold;
use crate::input::{PreviousShipInput, ShipInput};
use crate::item::{ItemKind, pressed_item};
use crate::machine::{
    Machine, MachineBody, MachineConfig, MachineKind, MachineSpot, PackedUp, machine_bundle,
};
use crate::obstacle::IsObstacle;
use crate::ship::{Ship, ShipInactive, Turret};
use crate::tug::{Tug, TugConfig, TugKind, TugTask, tug_bundle};
use crate::weld::{Weld, WeldStrength};
use crate::{SimRole, SimSet, SimTick, is_authoritative};

/// How many canisters a depot moors: half on either flank, in pairs from the rock up.
pub const BERTHS: usize = 8;

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct DepotConfig {
    pub body: MachineBody,
    pub collectors: u8,
    /// Its collectors fetch canisters within this distance (m).
    pub collect_range: f32,
    /// Where a berth holds its canister's centre: this far (m) out from the pylon's middle, the
    /// first pair this far along it from its centre, each next one `berth_spacing` further.
    pub berth_offset: f32,
    pub first_berth: f32,
    pub berth_spacing: f32,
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

impl Default for DepotConfig {
    fn default() -> Self {
        Self {
            body: MachineBody {
                half_size: Vec2::new(0.5, 2.6),
                density: 750.0,
                max_health: 160.0,
                light_radius: 10.0,
                strength: WeldStrength {
                    break_force: 20_000.0,
                    break_ticks: 8,
                },
            },
            collectors: 3,
            collect_range: 60.0,
            // Half the pylon, half a canister lying across, and a gap.
            berth_offset: 1.3,
            first_berth: -1.1,
            berth_spacing: 1.05,
            draw_range: 5.0,
            draw_speed: 2.5,
            draw_acceleration: 8.0,
            draw_turn_rate: 2.0,
            draw_ticks: 64 * 12,
        }
    }
}

impl DepotConfig {
    /// `-1` for the berths on the left (-X) flank, `1` for the right.
    fn berth_side(berth: u8) -> f32 {
        if berth.is_multiple_of(2) { -1.0 } else { 1.0 }
    }

    /// How a canister lies in `berth`, in the depot's frame: across, its tow ring outwards.
    pub fn berth_pose(&self, berth: u8) -> Isometry2d {
        let side = Self::berth_side(berth);
        let along = self.first_berth + self.berth_spacing * f32::from(berth / 2);
        Isometry2d::new(
            Vec2::new(side * self.berth_offset, along),
            Rot2::radians(-side * FRAC_PI_2),
        )
    }

    /// Where a collector tows a canister for `berth` that is at `canister`, all in the depot's
    /// frame: well out from the berth and off the rock, or first round the tip if the canister
    /// is on the other flank, so it doesn't swing into the pylon.
    pub(crate) fn delivery_point(&self, berth: u8, canister: Vec2) -> Vec2 {
        let berth = self.berth_pose(berth).translation;
        let along = if canister.x * berth.x < 0.0 {
            self.body.half_size.y + 4.5
        } else {
            berth.y.max(0.6)
        };
        Vec2::new(berth.x + berth.x.signum() * 2.7, along)
    }

    /// Where a collector waits, in the depot's frame: in pairs off the tip, with a gap between
    /// them, so a beam gets at the pylon to pack it up when every berth is full.
    pub fn perch(&self, perch: u8) -> Vec2 {
        let side = if perch.is_multiple_of(2) { -1.0 } else { 1.0 };
        let row = f32::from(perch / 2);
        Vec2::new(side * 1.3, self.body.half_size.y + 0.8 + row * 1.3)
    }

    /// The room it takes with every berth full and its collectors in, in its frame.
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

/// Why using a depot sets none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DepotRefusal {
    /// The hold has no depot.
    NoDepot,
    /// No rock along the turret within reach.
    NoRockInReach,
    /// Rocks, ships or machines are where it, its canisters or its collectors would be.
    NoRoom,
}

/// Finds where a ship can set a depot.
#[derive(SystemParam)]
pub struct DepotGround<'w, 's> {
    config: Res<'w, DepotConfig>,
    machine_config: Res<'w, MachineConfig>,
    canister_config: Res<'w, CanisterConfig>,
    spatial: SpatialQuery<'w, 's>,
    rocks: Query<'w, 's, (&'static Position, &'static Rotation), With<Asteroid>>,
    #[expect(clippy::type_complexity)]
    in_the_way: Query<'w, 's, (), Or<(IsObstacle, With<Ship>, With<Machine>)>>,
}

impl DepotGround<'_, '_> {
    /// Where `ship` would set a depot now, or why it can't. The authority sets it by this; a
    /// client tells its player why a press did nothing.
    pub fn spot(
        &self,
        ship: Entity,
        position: Vec2,
        turret: &Turret,
        hold: &Hold,
    ) -> Result<MachineSpot, DepotRefusal> {
        if hold.count(ItemKind::CanisterDepot) == 0 {
            return Err(DepotRefusal::NoDepot);
        }
        let spot = self
            .machine_config
            .rock_in_reach(&self.spatial, ship, position, turret, |hit| {
                self.rocks.contains(hit)
            })
            .ok_or(DepotRefusal::NoRockInReach)?;
        let pose = spot.standing_pose(&self.config.body);
        let footprint = self.config.footprint(&self.canister_config);
        let blocked = self
            .spatial
            .shape_intersections(
                &Collider::rectangle(footprint.width(), footprint.height()),
                pose * footprint.center(),
                pose.rotation.as_radians(),
                &SpatialQueryFilter::default(),
            )
            .into_iter()
            .any(|entity| self.in_the_way.contains(entity));
        if blocked {
            Err(DepotRefusal::NoRoom)
        } else {
            Ok(spot)
        }
    }
}

/// A depot at work, as it is this tick.
pub(crate) struct WorkingDepot {
    pub pose: Isometry2d,
    /// The rock it stands on.
    rock: Entity,
    linear_velocity: Vec2,
    /// rad/s.
    angular_velocity: f32,
}

impl WorkingDepot {
    /// How fast (m/s) the point `at` moves with it.
    pub fn velocity_at(&self, at: Vec2) -> Vec2 {
        self.linear_velocity + self.angular_velocity * (at - self.pose.translation).perp()
    }
}

/// The depots at work and their berths.
#[derive(SystemParam)]
pub(crate) struct Depots<'w, 's> {
    pub config: Res<'w, DepotConfig>,
    #[expect(clippy::type_complexity)]
    depots: Query<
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
    canisters: Query<'w, 's, &'static Canister>,
}

impl Depots<'_, '_> {
    /// The depot `entity`, if it is one and at work.
    pub fn get(&self, entity: Entity) -> Option<WorkingDepot> {
        working_depot(self.depots.get(entity).ok()?)
    }

    /// The free berth of `depot` for a canister that is at `canister`: on its side of the pylon
    /// if there is one, the nearest there.
    pub fn free_berth(&self, depot: Entity, canister: Vec2) -> Option<u8> {
        let at = self.get(depot)?.pose.inverse() * canister;
        let taken: Vec<u8> = self
            .canisters
            .iter()
            .filter_map(|canister| canister.custody.berth())
            .filter_map(|(berthed_at, berth)| (berthed_at == depot).then_some(berth))
            .collect();
        (0..BERTHS as u8)
            .filter(|berth| !taken.contains(berth))
            .min_by(|&a, &b| {
                let distance = |berth: u8| self.config.berth_pose(berth).translation.distance(at);
                let is_across = |berth: u8| DepotConfig::berth_side(berth) * at.x < 0.0;
                is_across(a)
                    .cmp(&is_across(b))
                    .then(distance(a).total_cmp(&distance(b)))
            })
    }
}

fn working_depot(
    (machine, position, rotation, linear_velocity, angular_velocity): (
        &Machine,
        &Position,
        &Rotation,
        &LinearVelocity,
        &AngularVelocity,
    ),
) -> Option<WorkingDepot> {
    match machine.kind {
        MachineKind::CanisterDepot => Some(WorkingDepot {
            pose: Isometry2d::new(position.0, Rot2::from(*rotation)),
            rock: machine.rock()?,
            linear_velocity: linear_velocity.0,
            angular_velocity: angular_velocity.0,
        }),
        MachineKind::Rig(_) => None,
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<DepotConfig>()
        .init_resource::<DepotConfig>()
        .add_systems(
            FixedUpdate,
            (
                set_depots
                    .in_set(SimSet::Control)
                    .after(crate::rig::set_rigs)
                    .run_if(is_authoritative),
                pack_collectors
                    .in_set(SimSet::Beams)
                    .after(crate::machine::pack_machines)
                    .before(crate::machine::despawn_packed_machines)
                    .run_if(is_authoritative),
                destroy_depots
                    .in_set(SimSet::Destruction)
                    .after(crate::machine::warn_owners)
                    .run_if(is_authoritative),
                (
                    let_canisters_go,
                    take_over_canisters.run_if(is_authoritative),
                    draw_canisters_in,
                )
                    .chain()
                    .in_set(SimSet::Gameplay)
                    .after(crate::machine::release_machines)
                    .after(crate::rig::push_out_canisters)
                    .before(crate::canister_mount::mount_reeled_canisters)
                    .before(crate::arena::soft_boundary),
                (carry_moored_canisters, set_collision_layers).after(SimSet::Gameplay),
            ),
        );
}

/// A press of the item button with a depot sets it where the turret points, if there is a rock
/// with room; the depot leaves the hold.
#[expect(clippy::type_complexity)]
pub(crate) fn set_depots(
    mut commands: Commands,
    tug_config: Res<TugConfig>,
    ground: DepotGround,
    mut ships: Query<
        (
            Entity,
            &Name,
            &ShipInput,
            &PreviousShipInput,
            &Position,
            &Turret,
            &mut Hold,
        ),
        (With<Ship>, Without<ShipInactive>),
    >,
) {
    for (ship, name, input, previous, position, turret, mut hold) in &mut ships {
        if pressed_item(input, previous) != Some(ItemKind::CanisterDepot) {
            continue;
        }
        let Ok(spot) = ground.spot(ship, position.0, turret, &hold) else {
            continue;
        };
        let Ok((rock_position, rock_rotation)) = ground.rocks.get(spot.rock) else {
            continue;
        };
        hold.remove_item(ItemKind::CanisterDepot);
        spawn_depot(
            &mut commands,
            &ground.config,
            &tug_config,
            name.clone(),
            spot,
            Isometry2d::new(rock_position.0, Rot2::from(*rock_rotation)),
        );
    }
}

/// Sets a depot of the ship named `owner` on `spot`, welded to its rock, which stands at
/// `rock_pose`, with its collectors on their perches.
pub fn spawn_depot(
    commands: &mut Commands,
    config: &DepotConfig,
    tug_config: &TugConfig,
    owner: Name,
    spot: MachineSpot,
    rock_pose: Isometry2d,
) -> Entity {
    let pose = spot.standing_pose(&config.body);
    let depot = commands
        .spawn((
            Name::new("Canister depot"),
            Breakable::CanisterDepot,
            machine_bundle(
                MachineKind::CanisterDepot,
                owner,
                &config.body,
                spot,
                rock_pose,
            ),
        ))
        .id();
    for perch in 0..config.collectors {
        commands.spawn(tug_bundle(
            tug_config,
            TugKind::Collector { perch },
            depot,
            pose * config.perch(perch),
        ));
    }
    depot
}

/// The collectors of a depot that is packed up go with it.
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

/// A depot shot apart is gone; its collectors go with it (`tug::destroy_tugs`) and its
/// canisters come off ([`let_canisters_go`]).
fn destroy_depots(
    mut commands: Commands,
    mut destroyed: MessageReader<Destroyed>,
    machines: Query<&Machine>,
) {
    for event in destroyed.read() {
        let is_depot = machines
            .get(event.entity)
            .is_ok_and(|machine| machine.kind == MachineKind::CanisterDepot);
        if is_depot {
            commands.entity(event.entity).despawn();
        }
    }
}

/// A canister comes off its depot when any beam but its collectors' takes it, or the depot
/// works no more. A ship other than the owner's that has it on its beam takes it for good: it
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
            matches!(tug.kind, TugKind::Collector { .. })
                && canister
                    .custody
                    .berth()
                    .is_none_or(|(depot, _)| depot == tug.home)
        });
        if is_ship && name != Some(owner) {
            canister.custody = Custody::Unowned;
        } else if canister.custody.berth().is_some() && !is_own_collector {
            canister.custody = canister.custody.cast_off();
        }
    }
    for (_, mut canister) in &mut canisters {
        let Some((depot, _)) = canister.custody.berth() else {
            continue;
        };
        let works = match machines.get(depot) {
            Ok(machine) => machine.is_working(),
            // A client isn't sent every depot whose canisters it sees.
            Err(_) => !role.is_authoritative(),
        };
        if !works {
            canister.custody = canister.custody.cast_off();
        }
    }
}

/// A collector that has its load close to a free berth, on that side of the pylon, lets go of it
/// and the depot takes over.
fn take_over_canisters(
    tick: Res<SimTick>,
    config: Res<DepotConfig>,
    mut tugs: Query<(&mut Tug, &TractorBeam)>,
    mut canisters: ParamSet<(Depots, Query<(&mut Canister, &Position)>)>,
) {
    for (mut tug, beam) in &mut tugs {
        let (TugKind::Collector { .. }, Some(load)) = (tug.kind, tug.task.load()) else {
            continue;
        };
        if beam.target() != Some(load) {
            continue;
        }
        let Some(depot) = canisters.p0().get(tug.home) else {
            continue;
        };
        let Ok(at) = canisters.p1().get(load).map(|(_, position)| position.0) else {
            continue;
        };
        let Some(berth) = canisters.p0().free_berth(tug.home, at) else {
            continue;
        };
        let berth_at = config.berth_pose(berth).translation;
        let local = depot.pose.inverse() * at;
        // Beside the pylon, not above or behind it.
        let is_beside = local.x * berth_at.x.signum() >= berth_at.x.abs();
        if !is_beside || local.distance(berth_at) > config.draw_range {
            continue;
        }
        if let Ok((mut canister, _)) = canisters.p1().get_mut(load)
            && let Some(owner) = canister.custody.owner().cloned()
        {
            canister.custody = Custody::DrawnIn {
                owner,
                depot: tug.home,
                berth,
                until_tick: tick.0 + config.draw_ticks as u64,
            };
            tug.task = TugTask::Waiting;
        }
    }
}

/// Puts depots, their collectors and the canisters they handle on their [`CollisionLayer`]s.
fn set_collision_layers(
    mut commands: Commands,
    mut towed: Local<EntityHashSet>,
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
            TugKind::Collector { .. } => {
                set(entity, layers, CollisionLayer::depot_haul());
                towed.extend(tug.task.load());
            }
            TugKind::Scavenger => {}
        }
    }
    for (entity, machine, layers) in &machines {
        match machine.kind {
            MachineKind::CanisterDepot => set(entity, layers, CollisionLayer::depot_haul()),
            MachineKind::Rig(_) => {}
        }
    }
    for (entity, canister, layers) in &canisters {
        let wanted = if canister.custody.berth().is_some() {
            CollisionLayer::berthed_canister()
        } else if towed.contains(&entity) {
            CollisionLayer::depot_haul()
        } else {
            CollisionLayers::default()
        };
        set(entity, layers, wanted);
    }
}

/// Moored canisters go where their rock goes. They are kinematic for it: joints to one rock for
/// a whole depot's worth of them shake each other loose.
#[expect(clippy::type_complexity)]
fn carry_moored_canisters(
    mut commands: Commands,
    rocks: Query<
        (&Position, &Rotation, &LinearVelocity, &AngularVelocity),
        (With<Asteroid>, Without<Canister>),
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
        let Ok((rock_position, rock_rotation, rock_velocity, rock_spin)) = rocks.get(weld.asteroid)
        else {
            continue;
        };
        let pose = weld.pose_on(Isometry2d::new(rock_position.0, Rot2::from(*rock_rotation)));
        position.0 = pose.translation;
        *rotation = Rotation::from(pose.rotation);
        velocity.0 = rock_velocity.0 + rock_spin.0 * (pose.translation - rock_position.0).perp();
        spin.0 = rock_spin.0;
    }
}

/// Canisters on their way into a berth: first in line with it and turned to fit, then straight
/// in, clear of their neighbours. The authority moors them once they are there, or lets them
/// go if it takes too long.
#[expect(clippy::type_complexity)]
fn draw_canisters_in(
    tick: Res<SimTick>,
    role: Res<SimRole>,
    config: Res<DepotConfig>,
    depots: Query<
        (
            &Machine,
            &Position,
            &Rotation,
            &LinearVelocity,
            &AngularVelocity,
        ),
        Without<Canister>,
    >,
    rocks: Query<(&Position, &Rotation), (With<Asteroid>, Without<Canister>)>,
    mut canisters: Query<(&mut Canister, Forces)>,
) {
    /// How far off (m, rad) its line into the berth a canister may be to go in, and to be
    /// moored.
    const IN_LINE: f32 = 0.12;
    const IN_BERTH: f32 = 0.06;
    for (mut canister, mut forces) in &mut canisters {
        let Custody::DrawnIn {
            ref owner,
            depot: depot_entity,
            berth,
            until_tick,
        } = canister.custody
        else {
            continue;
        };
        let owner = owner.clone();
        let Some(depot) = depots.get(depot_entity).ok().and_then(working_depot) else {
            continue;
        };
        if tick.0 >= until_tick && role.is_authoritative() {
            canister.custody = Custody::PushedOut { owner };
            continue;
        }
        let berth_pose = config.berth_pose(berth);
        let at = depot.pose.inverse() * forces.position();
        let turn = forces
            .rotation()
            .angle_to(depot.pose.rotation * berth_pose.rotation);
        let off = berth_pose.translation - at;
        if role.is_authoritative()
            && off.length() < IN_BERTH
            && turn.abs() < IN_BERTH
            && let Ok((rock_position, rock_rotation)) = rocks.get(depot.rock)
        {
            let rock_pose = Isometry2d::new(rock_position.0, Rot2::from(*rock_rotation));
            canister.custody = Custody::Moored {
                owner,
                depot: depot_entity,
                berth,
                weld: Weld::new(depot.rock, rock_pose, depot.pose * berth_pose),
            };
            continue;
        }
        let in_line = off.y.abs() < IN_LINE && turn.abs() < IN_LINE;
        let target = if in_line || off.x.abs() < IN_LINE {
            berth_pose.translation
        } else {
            // Clear of a canister in the next berth, however it is turned.
            berth_pose.translation + Vec2::X * berth_pose.translation.x.signum() * 1.6
        };
        let wanted = depot.velocity_at(forces.position())
            + depot.pose.rotation * ((target - at) * 3.0).clamp_length_max(config.draw_speed);
        let change = wanted - forces.linear_velocity();
        forces
            .apply_linear_acceleration((change * 10.0).clamp_length_max(config.draw_acceleration));
        let wanted_spin = depot.angular_velocity
            + (turn * 3.0).clamp(-config.draw_turn_rate, config.draw_turn_rate);
        let spin_change = wanted_spin - forces.angular_velocity();
        forces.apply_angular_acceleration((spin_change * 10.0).clamp(-10.0, 10.0));
    }
}
