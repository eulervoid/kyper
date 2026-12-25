//! Canister mounts (`docs/PLAN.md` §6.4): canisters a ship carries on its hull, beside its
//! cargo pods and bare frames ([`ShipStats::canister_mounts`]), instead of towing them.
//!
//! - **Mounting:** reeling a towed canister all the way in clamps it onto the free mount
//!   nearest to it, and the beam lets go. With no mount free it stays on the beam.
//! - **Releasing:** [`InventoryAction::DropCanister`] throws one out of the back
//!   ([`crate::inventory`]); filling and emptying one needs no beam
//!   ([`crate::canister::transfer_canisters`]).
//! - A mounted canister isn't in the hold: it takes none of its room, but its substances weigh
//!   on the ship like a hold's load (`ship::weigh_holds`).
//! - **Hits:** a hit landing on a mounted canister, or on the flank it hangs on, strikes the
//!   canister instead of the ship, ahead of the shield (`health::apply_damage`), and knocks it
//!   loose, for anyone to take; the hit that breaks it spills it like a loose one.
//! - The canisters of a ship that is destroyed or whose player left come off loose; docking
//!   takes them aboard the transport.
//!
//! The mounts are ship state, predicted like the hold; only the authoritative instance
//! spawns and despawns the canister bodies that come and go.

use std::f32::consts::TAU;

use avian2d::prelude::*;
use bevy::{ecs::entity::EntityHashSet, prelude::*};
use rand::RngExt;
use serde::{Deserialize, Serialize};

use crate::beam::{BeamConfig, BeamPull, TractorBeam};
use crate::breakup::{Breakable, spawn_breakup};
use crate::canister::{Canister, CanisterConfig, canister_bundle};
use crate::health::{Destroyed, Health};
use crate::hold::{HoldConfig, kilograms};
use crate::input::ShipInput;
use crate::pickup::PickupConfig;
use crate::rng::SimRng;
use crate::ship::{Ship, ShipInactive};
use crate::ship_stats::ShipStats;
use crate::substance::{Spill, SubstanceConfig, Substances, spawn_substance_pickups};
use crate::{SimRole, SimSet, SimTick, is_authoritative};

/// Hits this far (m) inside the hull's flank still land on the canister hanging there: a
/// shot's hit point lies on the collider's outline.
const FLANK_INSET: f32 = 0.1;

/// The canisters on a ship's hull, one slot per mount ([`ShipStats::canister_mounts`]).
#[derive(Component, Reflect, Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
pub struct CanisterMounts(Vec<Option<MountedCanister>>);

/// A canister on a mount: what it holds and how much more it takes before it breaks.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MountedCanister {
    pub substances: Substances,
    pub health: Health,
}

impl CanisterMounts {
    /// The ship's fitting changed: what is on a mount it still has stays.
    pub fn set_count(&mut self, count: usize) {
        self.0.resize(count, None);
    }

    /// One slot per mount, the empty ones `None`.
    pub fn slots(&self) -> &[Option<MountedCanister>] {
        &self.0
    }

    /// The occupied mounts and their canisters.
    pub fn mounted(&self) -> impl Iterator<Item = (usize, &MountedCanister)> {
        self.0
            .iter()
            .enumerate()
            .filter_map(|(mount, slot)| slot.as_ref().map(|canister| (mount, canister)))
    }

    pub fn get(&self, mount: usize) -> Option<&MountedCanister> {
        self.0.get(mount)?.as_ref()
    }

    pub fn get_mut(&mut self, mount: usize) -> Option<&mut MountedCanister> {
        self.0.get_mut(mount)?.as_mut()
    }

    pub fn has_free_mount(&self) -> bool {
        self.0.iter().any(Option::is_none)
    }

    /// Puts `canister` on `mount`, if it is there and free.
    pub fn mount(&mut self, mount: usize, canister: MountedCanister) -> bool {
        match self.0.get_mut(mount) {
            Some(slot @ None) => {
                *slot = Some(canister);
                true
            }
            Some(Some(_)) | None => false,
        }
    }

    /// Takes the canister off `mount`.
    pub fn release(&mut self, mount: usize) -> Option<MountedCanister> {
        self.0.get_mut(mount)?.take()
    }

    /// Takes every canister off.
    pub fn release_all(&mut self) -> Vec<(usize, MountedCanister)> {
        self.0
            .iter_mut()
            .enumerate()
            .filter_map(|(mount, slot)| slot.take().map(|canister| (mount, canister)))
            .collect()
    }

    /// The substances in all of them.
    pub fn substances(&self) -> Substances {
        let mut substances = Substances::NONE;
        for (_, canister) in self.mounted() {
            substances.add(canister.substances);
        }
        substances
    }

    /// The mass (kg) they add to the ship, and the angular inertia (kg·m²) about its
    /// centre of mass, from where they hang.
    pub fn mass_and_inertia(
        &self,
        stats: &ShipStats,
        config: &CanisterConfig,
        hold_config: &HoldConfig,
    ) -> (f32, f32) {
        self.mounted()
            .filter_map(|(mount, canister)| {
                let at = stats.canister_mounts.get(mount)?;
                let mass = config.mounted_kilograms
                    + kilograms(canister.substances.units() * hold_config.substance_grams);
                let lever = at.canister_centre(config.half_size) - stats.center_of_mass;
                Some((mass, mass * lever.length_squared()))
            })
            .fold(
                (0.0, 0.0),
                |(mass, inertia), (canister_mass, canister_inertia)| {
                    (mass + canister_mass, inertia + canister_inertia)
                },
            )
    }

    /// The occupied mount a hit at ship-local `local` lands on.
    pub fn struck(&self, stats: &ShipStats, config: &CanisterConfig, local: Vec2) -> Option<usize> {
        self.mounted().map(|(mount, _)| mount).find(|&mount| {
            stats
                .canister_mounts
                .get(mount)
                .is_some_and(|at| at.area(config.half_size, FLANK_INSET).contains(local))
        })
    }
}

/// A hit knocked the canister on `mount` off `ship` (`health::apply_damage`): it is loose
/// at `position` with what health it has left, or spills if it has none.
#[derive(Message, Clone, Copy, Debug)]
pub struct CanisterKnockedLoose {
    pub ship: Entity,
    pub mount: usize,
    pub canister: MountedCanister,
    pub position: Vec2,
    pub direction: Vec2,
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<CanisterMounts>()
        .add_message::<CanisterKnockedLoose>()
        .add_systems(
            FixedUpdate,
            (
                // After the other spills and drops, in a fixed order: they draw on the same
                // `SimRng`.
                (release_knocked_canisters, drop_canisters_of_destroyed_ships)
                    .chain()
                    .in_set(SimSet::Destruction)
                    .after(crate::transport::shoot_down_transports)
                    // Which stops the ship.
                    .before(crate::ship_end::destroy_ships)
                    .run_if(is_authoritative),
                // After the beams reeled; before canisters are filled, emptied or banked.
                mount_reeled_canisters
                    .in_set(SimSet::Gameplay)
                    .before(crate::inventory::take_pickups),
            ),
        );
}

/// A ship reeling in a canister its beam holds clamps it onto its free mount nearest to it,
/// once the rope is at its shortest (`BeamConfig::min_length`) and the canister close, and
/// the beam lets go. Two ships reeling in the same canister on one tick: the first gets
/// it.
pub(crate) fn mount_reeled_canisters(
    mut commands: Commands,
    role: Res<SimRole>,
    beam_config: Res<BeamConfig>,
    config: Res<CanisterConfig>,
    mut ships: Query<
        (
            &ShipInput,
            &ShipStats,
            &Position,
            &Rotation,
            &mut TractorBeam,
            &mut CanisterMounts,
        ),
        (With<Ship>, Without<ShipInactive>),
    >,
    canisters: Query<(&Canister, &Health, &Position)>,
) {
    let mut mounted = EntityHashSet::default();
    for (input, stats, position, rotation, mut beam, mut mounts) in &mut ships {
        let TractorBeam::Attached {
            target,
            pull: BeamPull::Rope { length },
            ..
        } = *beam
        else {
            continue;
        };
        if input.reel <= 0.0 || length > beam_config.min_length || mounted.contains(&target) {
            continue;
        }
        let Ok((canister, health, canister_position)) = canisters.get(target) else {
            continue;
        };
        let local = rotation.inverse() * (canister_position.0 - position.0);
        if local.length() > beam_config.min_length + config.half_size.length() {
            continue;
        }
        let nearest_free = mounts
            .slots()
            .iter()
            .zip(&stats.canister_mounts)
            .enumerate()
            .filter(|(_, (slot, _))| slot.is_none())
            .map(|(mount, (_, at))| (mount, at.canister_centre(config.half_size).distance(local)))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(mount, _)| mount);
        let Some(mount) = nearest_free else {
            continue;
        };
        mounts.mount(
            mount,
            MountedCanister {
                substances: canister.substances,
                health: *health,
            },
        );
        mounted.insert(target);
        *beam = TractorBeam::Broken;
        if role.is_authoritative() {
            commands.entity(target).despawn();
        }
    }
}

/// A canister coming off a mount, as a loose one at `position` that keeps its contents and
/// health. Authoritative.
pub(crate) fn spawn_released_canister(
    commands: &mut Commands,
    config: &CanisterConfig,
    canister: MountedCanister,
    position: Vec2,
    rotation: Rot2,
    velocity: Vec2,
) {
    let substances = canister.substances;
    commands
        .spawn((
            canister_bundle(config, Canister::unowned(substances), position, rotation),
            LinearVelocity(velocity),
        ))
        .insert(canister.health);
}

/// A knocked-off canister flies off the way the hit pushed it, from the ship's velocity; one
/// the hit broke spills its substances there.
pub(crate) fn release_knocked_canisters(
    mut commands: Commands,
    tick: Res<SimTick>,
    mut rng: ResMut<SimRng>,
    config: Res<CanisterConfig>,
    pickup_config: Res<PickupConfig>,
    substance_config: Res<SubstanceConfig>,
    mut knocked: MessageReader<CanisterKnockedLoose>,
    ships: Query<(&Rotation, &LinearVelocity)>,
) {
    for event in knocked.read() {
        let (rotation, velocity) = ships
            .get(event.ship)
            .map_or((Rot2::IDENTITY, Vec2::ZERO), |(rotation, velocity)| {
                (Rot2::from(*rotation), velocity.0)
            });
        let velocity = velocity + event.direction * config.knock_speed;
        if event.canister.health.current > 0.0 {
            spawn_released_canister(
                &mut commands,
                &config,
                event.canister,
                event.position,
                rotation,
                velocity,
            );
        } else {
            spawn_breakup(
                &mut commands,
                *tick,
                Breakable::Canister,
                event.position,
                velocity,
                4.0 * config.half_size.element_product(),
            );
            spawn_substance_pickups(
                &mut commands,
                &mut rng,
                &pickup_config,
                &substance_config,
                Spill {
                    substances: event.canister.substances,
                    origin: event.position,
                    velocity,
                    direction: event.direction,
                },
            );
        }
    }
}

/// A destroyed ship's canisters come off loose where they hung, flung outwards, however it
/// ends ([`crate::ship_end::ShipEnd`]).
pub(crate) fn drop_canisters_of_destroyed_ships(
    mut commands: Commands,
    mut rng: ResMut<SimRng>,
    config: Res<CanisterConfig>,
    pickup_config: Res<PickupConfig>,
    mut destroyed: MessageReader<Destroyed>,
    mut ships: Query<
        (
            &ShipStats,
            &Position,
            &Rotation,
            &LinearVelocity,
            &mut CanisterMounts,
        ),
        With<Ship>,
    >,
) {
    for event in destroyed.read() {
        let Ok((stats, position, rotation, velocity, mut mounts)) = ships.get_mut(event.entity)
        else {
            continue;
        };
        drop_mounted_canisters(
            &mut commands,
            &mut rng,
            &config,
            &pickup_config,
            &mut mounts,
            stats,
            Isometry2d::new(position.0, Rot2::from(*rotation)),
            velocity.0,
        );
    }
}

/// All canisters on the `mounts` of a ship at `pose` come off loose where they hung, flung
/// outwards from its `velocity`. Authoritative.
pub(crate) fn drop_mounted_canisters(
    commands: &mut Commands,
    rng: &mut SimRng,
    config: &CanisterConfig,
    pickup_config: &PickupConfig,
    mounts: &mut CanisterMounts,
    stats: &ShipStats,
    pose: Isometry2d,
    velocity: Vec2,
) {
    for (mount, canister) in mounts.release_all() {
        let Some(at) = stats.canister_mounts.get(mount) else {
            continue;
        };
        let centre = at.canister_centre(config.half_size);
        let outwards = pose.rotation * Vec2::X * centre.x.signum();
        let speed = pickup_config.drop_speed * rng.random_range(0.5..1.0);
        let spin = Rot2::radians(rng.random_range(-0.1..0.1) * TAU);
        spawn_released_canister(
            commands,
            config,
            canister,
            pose * centre,
            pose.rotation * spin,
            velocity + outwards * speed,
        );
    }
}
