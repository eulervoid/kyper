//! Canister depots (`docs/PLAN.md` §6.4): one place for the canisters of a ship's rigs.
//!
//! A depot is an item. Used with the turret on any rock within reach, it is set up there as a
//! machine ([`crate::machine`]) if there is room ([`DepotGround::spot`]): a pylon standing on
//! the rock with berths along its flanks and its collectors on perches at its tip, which fetch and
//! moor the canisters of its owner's machines ([`crate::mooring`]).

use avian2d::prelude::*;
use bevy::{ecs::system::SystemParam, prelude::*};

use crate::asteroid::Asteroid;
use crate::breakup::Breakable;
use crate::health::Destroyed;
use crate::hold::Hold;
use crate::input::{PreviousShipInput, ShipInput};
use crate::item::{ItemKind, pressed_item};
use crate::machine::{
    Machine, MachineBody, MachineConfig, MachineKind, MachineSite, MachineSpot, Owner,
    machine_bundle,
};
use crate::mooring::{Intake, MooringRoom, Moorings, spawn_collectors};
use crate::ship::{Ship, ShipInactive, Turret};
use crate::tug::TugConfig;
use crate::weld::WeldStrength;
use crate::{SimSet, is_authoritative};

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct DepotConfig {
    pub body: MachineBody,
    pub moorings: Moorings,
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
            moorings: Moorings {
                intake: Intake::BothFlanks,
                collectors: 3,
                collect_range: 60.0,
                // Half the pylon, half a canister lying across, and a gap.
                berth_offset: 1.3,
                first_berth: -1.1,
                berth_spacing: 1.05,
                first_perch: 3.4,
                draw_range: 5.0,
                draw_speed: 2.5,
                draw_acceleration: 8.0,
                draw_turn_rate: 2.0,
                draw_ticks: 64 * 12,
            },
        }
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
    room: MooringRoom<'w, 's>,
    rocks: Query<'w, 's, (&'static Position, &'static Rotation), With<Asteroid>>,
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
            .rock_in_reach(&self.room.spatial, ship, position, turret, |hit| {
                self.rocks.contains(hit)
            })
            .ok_or(DepotRefusal::NoRockInReach)?;
        let pose = spot.standing_pose(&self.config.body);
        let anything = SpatialQueryFilter::default();
        if self.room.is_free(&self.config.moorings, pose, &anything) {
            Ok(spot)
        } else {
            Err(DepotRefusal::NoRoom)
        }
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
                destroy_depots
                    .in_set(SimSet::Destruction)
                    .after(crate::machine::warn_owners)
                    .run_if(is_authoritative),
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
                Owner::Ship(owner),
                &config.body,
                MachineSite::OnRock { spot, rock_pose },
            ),
        ))
        .id();
    spawn_collectors(commands, tug_config, &config.moorings, depot, pose);
    depot
}

/// A depot shot apart is gone; its collectors go with it (`tug::destroy_tugs`) and its
/// canisters come off (`mooring::let_canisters_go`).
pub(crate) fn destroy_depots(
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
