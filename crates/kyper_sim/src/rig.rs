//! Rigs (`docs/PLAN.md` §6.4): drills that work on their own.
//!
//! A rig is an item. Used with the turret on a rock with crystals within `reach` ([`rig_spot`]), it is
//! set up there as a machine ([`crate::machine`]) and drills into its store, slower than a ship
//! ([`RigConfig::speed`], [`crate::drill`]) but for as long as it stands. Each time the store
//! holds a canister's worth, it pushes it out as a full canister ([`crate::canister`]), loose
//! beside it, for whoever comes for it. The ship that set it stays free to fly, so a rig is
//! an operation to guard: it is loud ([`crate::noise`]), it can be shot, and a beam that
//! pulls it hard enough tears it off, after which it drills nothing. While it drills, its
//! work lights are a [`LightSource`](crate::light::LightSource): it lights itself and whoever comes near it for every
//! observer, so it is seen from afar. Packed up, it leaves its store behind in a canister.
//!
//! There are two kinds ([`RigKind`]). A mining rig pushes out what it drills. A compressing rig
//! takes common crystals only, and presses them in its store into condensed ones
//! ([`press_commons`]): fewer credits in the same time, but far less to carry.

use avian2d::prelude::*;
use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::asteroid::Asteroid;
use crate::breakup::Breakable;
use crate::canister::{Canister, CanisterConfig, canister_bundle};
use crate::crystal::{
    CrystalConfig, CrystalDeposit, CrystalKind, Crystals, DepositKind, Spill, spawn_crystal_pickups,
};
use crate::drill::{DrillConfig, UnitProgress};
use crate::health::Destroyed;
use crate::hold::Hold;
use crate::input::{PreviousShipInput, ShipInput};
use crate::item::{ItemKind, pressed_item};
use crate::machine::{Machine, MachineBody, MachineKind, PackedUp, machine_bundle};
use crate::pickup::PickupConfig;
use crate::rng::SimRng;
use crate::ship::{Ship, ShipInactive, Turret};
use crate::survey::Survey;
use crate::weld::WeldStrength;
use crate::{SimSet, is_authoritative};

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct RigConfig {
    /// How far (m) along its turret from its centre a ship can set a rig.
    pub reach: f32,
    pub mining: RigSpec,
    pub compressing: RigSpec,
    /// Units of each kind a mining rig pushes out in a canister: the rarer the kind, the slower
    /// it drills and the fewer, so a canister of any kind takes it about as long.
    pub common_canister_units: u32,
    pub rare_canister_units: u32,
    pub exotic_canister_units: u32,
    /// Units of condensed crystal a compressing rig pushes out in a canister.
    pub condensed_canister_units: u32,
    /// Units of common crystal it presses into one of condensed.
    pub commons_per_condensed: u32,
}

/// What a kind of rig is like.
#[derive(Reflect, Debug, Clone)]
pub struct RigSpec {
    /// How fast it drills, against a ship's drill ([`DrillConfig::rate`]).
    pub speed: f32,
    pub body: MachineBody,
}

impl Default for RigConfig {
    fn default() -> Self {
        Self {
            reach: 12.0,
            mining: RigSpec {
                speed: 0.4,
                body: MachineBody {
                    half_size: Vec2::new(1.2, 1.0),
                    density: 750.0,
                    max_health: 160.0,
                    // A ship's own pool is 6 m, a flare's 20 m.
                    light_radius: 12.0,
                    strength: WeldStrength {
                        break_force: 20_000.0,
                        break_ticks: 8,
                    },
                },
            },
            compressing: RigSpec {
                speed: 0.5,
                body: MachineBody {
                    half_size: Vec2::new(1.4, 1.2),
                    density: 800.0,
                    max_health: 200.0,
                    light_radius: 12.0,
                    strength: WeldStrength {
                        break_force: 20_000.0,
                        break_ticks: 8,
                    },
                },
            },
            // About 80 s each.
            common_canister_units: 40,
            rare_canister_units: 13,
            exotic_canister_units: 6,
            // About 130 s, worth half as much again as a mining rig's of commons.
            condensed_canister_units: 10,
            commons_per_condensed: 8,
        }
    }
}

impl RigConfig {
    pub fn of(&self, kind: RigKind) -> &RigSpec {
        match kind {
            RigKind::Mining => &self.mining,
            RigKind::Compressing => &self.compressing,
        }
    }

    /// Units a second a `rig` drills out of a rock with crystals of `kind` that yields enough.
    pub fn rate(&self, rig: RigKind, kind: DepositKind, drill_config: &DrillConfig) -> f32 {
        self.of(rig).speed * drill_config.rate(kind)
    }

    /// Units a mining rig on crystals of `kind` pushes out in a canister.
    pub fn canister_units(&self, kind: DepositKind) -> u32 {
        match kind {
            DepositKind::Common => self.common_canister_units,
            DepositKind::Rare => self.rare_canister_units,
            DepositKind::Exotic => self.exotic_canister_units,
        }
    }

    /// How full (0..1) the `store` of a `rig` is with a canister's worth.
    pub fn store_fill(&self, rig: RigKind, store: &Crystals) -> f32 {
        match rig {
            RigKind::Mining => DepositKind::BY_WORTH
                .into_iter()
                .map(|kind| {
                    let units = store.units_of(kind.crystal());
                    units as f32 / self.canister_units(kind).max(1) as f32
                })
                .sum(),
            RigKind::Compressing => {
                let pressed = store.units_of(CrystalKind::Condensed) as f32;
                (pressed + self.press_fill(store)) / self.condensed_canister_units.max(1) as f32
            }
        }
    }

    /// How much (0..1) of the common crystals for the next unit of condensed is in `store`.
    pub fn press_fill(&self, store: &Crystals) -> f32 {
        store.units_of(CrystalKind::Common) as f32 / self.commons_per_condensed.max(1) as f32
    }
}

#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RigKind {
    /// Pushes out what it drills.
    Mining,
    /// Drills common crystals only and presses them into condensed ones.
    Compressing,
}

impl RigKind {
    pub const ALL: [RigKind; 2] = [RigKind::Mining, RigKind::Compressing];

    /// The item it is set up from.
    pub fn item(self) -> ItemKind {
        match self {
            RigKind::Mining => ItemKind::MiningRig,
            RigKind::Compressing => ItemKind::CompressingRig,
        }
    }

    /// The rig that is set up from `item`, if it is one.
    pub fn of_item(item: ItemKind) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.item() == item)
    }

    /// Whether it works on a rock with crystals of `kind`.
    pub fn drills(self, kind: DepositKind) -> bool {
        match self {
            RigKind::Mining => true,
            RigKind::Compressing => kind == DepositKind::Common,
        }
    }
}

/// What makes a [`Machine`] a rig: the units it drilled, or pressed out of them, since it last
/// pushed out a canister.
#[derive(Component, Reflect, Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[require(UnitProgress)]
pub struct Rig {
    pub store: Crystals,
}

/// Why using a rig sets none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RigRefusal {
    /// The hold has no rig of this kind.
    NoRig,
    /// No rock along the turret within `reach`.
    NoRockInReach,
    /// The rock there has no crystals, as far as the ship knows.
    NoCrystals,
    /// This kind of rig doesn't drill the crystals in it.
    WrongCrystals,
}

/// The rocks a rig can be set on: their pose and deposit, if any.
pub type RigRocks<'w, 's> = Query<
    'w,
    's,
    (
        &'static Position,
        &'static Rotation,
        Option<&'static CrystalDeposit>,
    ),
    With<Asteroid>,
>;

/// Where on a rock a rig is set: a point on its surface and the outward normal there, both
/// in world space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RigSpot {
    pub rock: Entity,
    pub surface: Vec2,
    pub normal: Vec2,
}

/// Where a ship would set a rig of `kind` now, or why it can't. The authority sets it by this; a
/// client tells its player why a press did nothing.
#[allow(clippy::too_many_arguments)]
pub fn rig_spot(
    config: &RigConfig,
    kind: RigKind,
    spatial: &SpatialQuery,
    rocks: &RigRocks,
    ship: Entity,
    position: Vec2,
    turret: &Turret,
    hold: &Hold,
    survey: &Survey,
) -> Result<RigSpot, RigRefusal> {
    if hold.count(kind.item()) == 0 {
        return Err(RigRefusal::NoRig);
    }
    let direction = Dir2::new(turret.direction()).unwrap_or(Dir2::Y);
    let filter = SpatialQueryFilter::from_excluded_entities([ship]);
    let hit = spatial
        .cast_ray(position, direction, config.reach, true, &filter)
        .ok_or(RigRefusal::NoRockInReach)?;
    let (_, _, deposit) = rocks
        .get(hit.entity)
        .map_err(|_| RigRefusal::NoRockInReach)?;
    let deposit = deposit
        .or_else(|| survey.deposit_in(hit.entity))
        .ok_or(RigRefusal::NoCrystals)?;
    if !kind.drills(deposit.kind) {
        return Err(RigRefusal::WrongCrystals);
    }
    Ok(RigSpot {
        rock: hit.entity,
        surface: position + *direction * hit.distance,
        normal: hit.normal,
    })
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<RigConfig>()
        .register_type::<Rig>()
        .init_resource::<RigConfig>()
        .add_systems(
            FixedUpdate,
            (
                set_rigs
                    .in_set(SimSet::Control)
                    .after(crate::smoke::drop_smoke)
                    .after(crate::mine::drop_mines)
                    .run_if(is_authoritative),
                leave_stores_behind
                    .in_set(SimSet::Beams)
                    .after(crate::machine::pack_machines)
                    .before(crate::machine::despawn_packed_machines)
                    .run_if(is_authoritative),
                (press_commons, push_out_canisters)
                    .chain()
                    .in_set(SimSet::Gameplay)
                    .after(crate::machine::release_machines)
                    .before(crate::inventory::take_pickups)
                    .before(crate::pickup::pull_crystals)
                    .before(crate::arena::soft_boundary)
                    .run_if(is_authoritative),
                spill_destroyed_rigs
                    .in_set(SimSet::Destruction)
                    .after(crate::asteroid::split_asteroids)
                    .after(crate::machine::warn_owners)
                    .before(crate::canister::burst_destroyed_canisters)
                    .run_if(is_authoritative),
            ),
        );
}

/// A press of the item button with a rig sets it where the turret points, if there is a
/// rock with crystals there, showing or found by the ship's prospectors; the rig leaves the
/// hold.
#[allow(clippy::type_complexity)]
fn set_rigs(
    mut commands: Commands,
    config: Res<RigConfig>,
    spatial: SpatialQuery,
    rocks: RigRocks,
    mut ships: Query<
        (
            Entity,
            &Name,
            &ShipInput,
            &PreviousShipInput,
            &Position,
            &Turret,
            &mut Hold,
            &Survey,
        ),
        (With<Ship>, Without<ShipInactive>),
    >,
) {
    for (ship, name, input, previous, position, turret, mut hold, survey) in &mut ships {
        let Some(kind) = pressed_item(input, previous).and_then(RigKind::of_item) else {
            continue;
        };
        let Ok(spot) = rig_spot(
            &config, kind, &spatial, &rocks, ship, position.0, turret, &hold, survey,
        ) else {
            continue;
        };
        let Ok((rock_position, rock_rotation, _)) = rocks.get(spot.rock) else {
            continue;
        };
        hold.remove_item(kind.item());
        spawn_rig(
            &mut commands,
            &config,
            kind,
            name.clone(),
            spot,
            Isometry2d::new(rock_position.0, Rot2::from(*rock_rotation)),
        );
    }
}

/// How a rig stands on `spot`: on the surface, bottom (-Y) towards the rock.
pub(crate) fn standing_pose(body: &MachineBody, spot: &RigSpot) -> Isometry2d {
    Isometry2d::new(
        spot.surface + spot.normal * (body.half_size.y + 0.05),
        Rot2::radians(Vec2::Y.angle_to(spot.normal)),
    )
}

/// Sets a drilling rig of `kind` of the ship named `owner` on `spot`, welded to its rock, which stands at
/// `rock_pose`.
pub fn spawn_rig(
    commands: &mut Commands,
    config: &RigConfig,
    kind: RigKind,
    owner: Name,
    spot: RigSpot,
    rock_pose: Isometry2d,
) -> Entity {
    let body = &config.of(kind).body;
    let pose = standing_pose(body, &spot);
    let name = match kind {
        RigKind::Mining => "Mining rig",
        RigKind::Compressing => "Compressing rig",
    };
    commands
        .spawn((
            Name::new(name),
            Rig::default(),
            Breakable::Rig(kind),
            machine_bundle(
                MachineKind::Rig(kind),
                owner,
                body,
                pose,
                spot.rock,
                rock_pose,
            ),
        ))
        .id()
}

/// A compressing rig presses the commons in its store into condensed crystal, as soon as there
/// are enough for a unit.
fn press_commons(config: Res<RigConfig>, mut rigs: Query<(&mut Rig, &Machine)>) {
    for (mut rig, machine) in &mut rigs {
        let units = match machine.kind {
            MachineKind::Rig(RigKind::Compressing) => {
                rig.store.units_of(CrystalKind::Common) / config.commons_per_condensed.max(1)
            }
            MachineKind::Rig(RigKind::Mining) => 0,
        };
        if units > 0 {
            let commons = units * config.commons_per_condensed;
            rig.store.take_of(CrystalKind::Common, commons);
            rig.store.add(Crystals::of(CrystalKind::Condensed, units));
        }
    }
}

/// A drilling rig with a full store pushes it out as a canister beside it.
fn push_out_canisters(
    mut commands: Commands,
    config: Res<RigConfig>,
    canister_config: Res<CanisterConfig>,
    mut rigs: Query<(&mut Rig, &Machine, &Position, &Rotation, &LinearVelocity)>,
) {
    for (mut rig, machine, position, rotation, velocity) in &mut rigs {
        let MachineKind::Rig(kind) = machine.kind;
        if !machine.is_working() || config.store_fill(kind, &rig.store) < 1.0 {
            continue;
        }
        commands.spawn(pushed_out_canister(
            &config.of(kind).body,
            &canister_config,
            std::mem::take(&mut rig.store),
            (position, rotation, velocity),
        ));
    }
}

/// A rig that is packed up leaves what it has in store behind in a canister.
fn leave_stores_behind(
    mut commands: Commands,
    config: Res<RigConfig>,
    canister_config: Res<CanisterConfig>,
    mut packed_up: MessageReader<PackedUp>,
    rigs: Query<(&Rig, &Machine, &Position, &Rotation, &LinearVelocity)>,
) {
    for event in packed_up.read() {
        let Ok((rig, machine, position, rotation, velocity)) = rigs.get(event.machine) else {
            continue;
        };
        let MachineKind::Rig(kind) = machine.kind;
        if !rig.store.is_empty() {
            commands.spawn(pushed_out_canister(
                &config.of(kind).body,
                &canister_config,
                rig.store,
                (position, rotation, velocity),
            ));
        }
    }
}

/// A canister with `crystals`, out of the side of a rig, away from the rock, drifting off
/// slowly.
fn pushed_out_canister(
    body: &MachineBody,
    canister_config: &CanisterConfig,
    crystals: Crystals,
    (position, rotation, velocity): (&Position, &Rotation, &LinearVelocity),
) -> impl Bundle + use<> {
    let side = *rotation * Vec2::X;
    let offset = body.half_size.x + canister_config.half_size.x + 0.3;
    (
        canister_bundle(
            canister_config,
            Canister { crystals },
            position.0 + side * offset,
            Rot2::from(*rotation),
        ),
        LinearVelocity(velocity.0 + side * 0.8),
    )
}

/// A rig shot apart spills what it drilled.
fn spill_destroyed_rigs(
    mut commands: Commands,
    mut rng: ResMut<SimRng>,
    pickup_config: Res<PickupConfig>,
    crystal_config: Res<CrystalConfig>,
    mut destroyed: MessageReader<Destroyed>,
    rigs: Query<(&Rig, &Position, &LinearVelocity)>,
) {
    for event in destroyed.read() {
        let Ok((rig, position, velocity)) = rigs.get(event.entity) else {
            continue;
        };
        spawn_crystal_pickups(
            &mut commands,
            &mut rng,
            &pickup_config,
            &crystal_config,
            Spill {
                crystals: rig.store,
                origin: position.0,
                velocity: velocity.0,
                direction: Vec2::ZERO,
            },
        );
        commands.entity(event.entity).despawn();
    }
}
