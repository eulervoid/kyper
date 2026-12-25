//! Ship weapons and projectiles.
//!
//! A ship has one fitted weapon ([`Weapons`]), the trigger fires it, and it carries spare
//! ones in its hold ([`Hold`]): equipping a spare ([`InventoryAction::Equip`]) fits it and
//! puts the fitted one into the hold ([`equip_weapons`]); the gun can't fire for a moment
//! while it is swapped. Every weapon is loot: found as a pickup
//! ([`crate::pickup::Pickup::Weapon`]), dropped by a destroyed ship, extracted with it.
//!
//! - The **mining laser** is a continuous beam while the trigger is held: it eats through
//!   rocks and knocks substances off them, but barely scratches a shield. It fires no
//!   projectile: every tick its beam damages the first thing along it ([`MiningLaserBeam`]).
//! - The **cannon** (the free loadout's weapon) fires bolts as long as the trigger is held, but every shot heats it up:
//!   a few shots in a row overheat it, and it is locked until it has cooled down.
//! - The **charge cannon** charges while the trigger is held and fires one shot when it is
//!   let go, or by itself once held too long. The longer it charged, the harder the shot.
//! - The **grenade launcher** fires a slow shell every so often while the trigger is held.
//!   The shell explodes ([`crate::explosion`]) where it hits and where it runs out, so it
//!   hurts everything in its blast, the shooter too: firing at something close is a risk.
//! - The **ion cannon** fires one shot at a time while the trigger is held: three of them
//!   break a full shield, but past it they do next to nothing, except that they slow the
//!   engines of the ship they hit for a moment ([`crate::ionization`]). It never blows a ship up.
//!
//! Each weapon's barrel is its own length, so its shots leave the turret at its own
//! `muzzle_offset`.
//!
//! Projectiles are collider-less kinematic bodies (so Avian moves and interpolates them) that
//! raycast ahead each tick to find hits. This is cheap, can't tunnel, and is easy to predict
//! over the network.
//!
//! Where a shot lands, the authoritative sim leaves a [`ProjectileHit`]: a short-lived entity
//! rather than a message, like an `Explosion`, so it replicates and the client shows the hit
//! from replicated state (messages are re-emitted during rollback). A shell's explosion is
//! spawned by the authoritative sim only for the same reason.

use avian2d::prelude::*;
use bevy::{
    ecs::{entity::MapEntities, system::SystemParam},
    prelude::*,
};
use serde::{Deserialize, Serialize};

use crate::asteroid::Asteroid;
use crate::explosion::{Blast, Burst, spawn_explosion};
use crate::guards::{GuardShip, firepower};
use crate::health::{Damage, DamageKind, HitArea, Shield};
use crate::hold::Hold;
use crate::input::{InventoryAction, PreviousShipInput, ShipInput};
use crate::inventory::InventoryConfig;
use crate::loadout::Loadout;
use crate::match_loop::MatchState;
use crate::pickup::Pickup;
use crate::ship::{Ship, ShipControls, ShipInactive, Turret};
use crate::{SimRole, SimSet, SimTick};

/// How long (ticks) a [`ProjectileHit`] stays around: long enough to replicate and be shown.
pub const PROJECTILE_HIT_TICKS: u64 = 16;

/// The mining laser: a continuous beam, strong on rocks and weak on shields. It burns at full
/// strength up to `full_strength_range` from the muzzle, then weaker and weaker until it
/// fades out at its `range` ([`MiningLaserConfig::strength`]).
#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct MiningLaserConfig {
    /// How far (m) the beam reaches from the muzzle.
    pub range: f32,
    /// How far (m) from the muzzle the beam keeps its full strength.
    pub full_strength_range: f32,
    /// Damage per second to an asteroid.
    pub rock_damage_per_second: f32,
    /// Damage per second to a shield with charge left.
    pub shield_damage_per_second: f32,
    /// Damage per second to everything else: bare hulls, derelicts, hazards, canisters.
    pub hull_damage_per_second: f32,
    /// Distance from the ship centre where the beam starts: the emitter's lens.
    pub muzzle_offset: f32,
}

impl Default for MiningLaserConfig {
    fn default() -> Self {
        Self {
            range: 30.0,
            // Well past the AI's mining standoff (`AiConfig::mining_standoff`, 9 m from the
            // substance, about 7 m from the muzzle).
            full_strength_range: 12.0,
            // A 3 m rock (about 42 health) breaks in about a second.
            rock_damage_per_second: 40.0,
            // A full shield (100) takes 25 s.
            shield_damage_per_second: 4.0,
            // A medium ship's main parts (40) go in about 2 s.
            hull_damage_per_second: 20.0,
            // The emitter's lens sits 1.6 m out (`tools/cad/kyper_cad/turrets.py`).
            muzzle_offset: 1.7,
        }
    }
}

impl MiningLaserConfig {
    /// How strong the beam is `distance` (m) from the muzzle, from 1 (full) to 0: full up
    /// to `full_strength_range`, then easing out to nothing at `range`. Scales its damage
    /// and how bright it is drawn.
    pub fn strength(&self, distance: f32) -> f32 {
        let fade = self.range - self.full_strength_range;
        if fade <= 0.0 {
            return if distance <= self.range { 1.0 } else { 0.0 };
        }
        let t = ((distance - self.full_strength_range) / fade).clamp(0.0, 1.0);
        1.0 - t * t * (3.0 - 2.0 * t)
    }

    /// Damage per second at full strength.
    pub fn damage_per_second(&self, surface: HitSurface) -> f32 {
        match surface {
            HitSurface::Rock => self.rock_damage_per_second,
            HitSurface::Shield => self.shield_damage_per_second,
            HitSurface::Hull => self.hull_damage_per_second,
        }
    }
}

/// The cannon's bolts, which sentries fire too.
#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct CannonConfig {
    /// Ticks between shots (64 ticks = 1 s).
    pub cooldown_ticks: u32,
    /// Projectile speed relative to the ship (m/s).
    pub muzzle_speed: f32,
    pub damage: f32,
    /// Impulse pushing the ship backwards per shot (N·s).
    pub recoil_impulse: f32,
    /// Impulse applied to whatever is hit (N·s).
    pub hit_impulse: f32,
    pub lifetime_ticks: u32,
    /// Distance from the ship centre where projectiles spawn.
    pub muzzle_offset: f32,
    /// Heat each shot adds; the cannon overheats at 1.
    pub heat_per_shot: f32,
    /// Heat the cannon loses per second, firing or not.
    pub cooling_per_second: f32,
    /// How long (ticks) an overheated cannon stays locked.
    pub overheat_ticks: u32,
}

impl Default for CannonConfig {
    fn default() -> Self {
        Self {
            cooldown_ticks: 8,
            muzzle_speed: 60.0,
            damage: 10.0,
            recoil_impulse: 150.0,
            hit_impulse: 1000.0,
            lifetime_ticks: 90,
            // Just past the hull's farthest point (the nose corners, 1.44 m out).
            muzzle_offset: 1.6,
            // Held down (8 shots a second), the fifth shot in a row overheats it; tapping
            // about twice a second never does.
            heat_per_shot: 0.28,
            cooling_per_second: 0.6,
            overheat_ticks: 96,
        }
    }
}

impl CannonConfig {
    /// A bolt from `shooter`, fired at `tick`.
    pub fn bolt(&self, shooter: Entity, tick: SimTick) -> Projectile {
        Projectile {
            shooter,
            fired_tick: tick.0,
            expires_tick: tick.0 + self.lifetime_ticks as u64,
            kind: ProjectileKind::Bolt,
            payload: Payload::Impact {
                damage: self.damage,
                impulse: self.hit_impulse,
            },
        }
    }
}

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct ChargeCannonConfig {
    /// How long (ticks) it takes to charge fully.
    pub full_charge_ticks: u32,
    /// Held this long (ticks), it fires by itself.
    pub longest_hold_ticks: u32,
    /// Damage of a shot fired at once and of a fully charged one; in between it grows
    /// with the charge.
    pub min_damage: f32,
    pub max_damage: f32,
    /// Projectile speed relative to the ship (m/s).
    pub muzzle_speed: f32,
    /// Recoil and hit impulses of a fully charged shot (N·s); a weaker one has its share.
    pub recoil_impulse: f32,
    pub hit_impulse: f32,
    /// Ticks after a shot before it starts charging again.
    pub cooldown_ticks: u32,
    pub lifetime_ticks: u32,
    /// Distance from the ship centre where projectiles spawn: just past the rails.
    pub muzzle_offset: f32,
}

impl Default for ChargeCannonConfig {
    fn default() -> Self {
        Self {
            full_charge_ticks: 96,
            longest_hold_ticks: 160,
            min_damage: 10.0,
            // A full charge breaks more than half a shield.
            max_damage: 60.0,
            muzzle_speed: 90.0,
            recoil_impulse: 750.0,
            hit_impulse: 5000.0,
            cooldown_ticks: 32,
            lifetime_ticks: 64,
            // The railgun's rails reach 1.8 m out (`tools/cad/kyper_cad/turrets.py`).
            muzzle_offset: 1.95,
        }
    }
}

impl ChargeCannonConfig {
    /// How charged (`0..=1`) a charge started at `since_tick` is at `tick`.
    pub fn charge(&self, since_tick: u64, tick: u64) -> f32 {
        (tick.saturating_sub(since_tick) as f32 / self.full_charge_ticks.max(1) as f32).min(1.0)
    }

    /// Damage of a shot fired at `charge` (`0..=1`).
    pub fn damage(&self, charge: f32) -> f32 {
        self.min_damage + (self.max_damage - self.min_damage) * charge
    }

    /// How long (ticks) it has to charge for a shot of `damage`.
    pub fn ticks_to_charge(&self, damage: f32) -> u32 {
        let charge = (damage - self.min_damage) / (self.max_damage - self.min_damage).max(1e-6);
        (charge.clamp(0.0, 1.0) * self.full_charge_ticks as f32).ceil() as u32
    }
}

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct GrenadeLauncherConfig {
    /// Ticks between shots while the trigger is held.
    pub cooldown_ticks: u32,
    /// Shell speed relative to the ship (m/s): slow enough to dodge at range.
    pub muzzle_speed: f32,
    /// Impulse pushing the ship backwards per shot (N·s).
    pub recoil_impulse: f32,
    /// A shell explodes when it runs out, this many ticks after it was fired.
    pub lifetime_ticks: u32,
    /// Distance from the ship centre where shells spawn: just past the short barrel.
    pub muzzle_offset: f32,
    /// The shell's explosion.
    pub blast: Blast,
}

impl Default for GrenadeLauncherConfig {
    fn default() -> Self {
        Self {
            // One shot every 1.5 s.
            cooldown_ticks: 96,
            muzzle_speed: 32.0,
            recoil_impulse: 625.0,
            // About 55 m out (from a still ship).
            lifetime_ticks: 112,
            // The barrel ends 1.05 m out (`tools/cad/kyper_cad/turrets.py`).
            muzzle_offset: 1.2,
            // Harder than a mine (7 m, 70) in a smaller radius: a direct hit breaks a
            // full shield.
            blast: Blast {
                radius: 4.5,
                damage: 75.0,
                impulse: 4500.0,
            },
        }
    }
}

/// The ion cannon: the best weapon against shields, and nearly harmless past them.
#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct IonCannonConfig {
    /// Ticks between shots while the trigger is held.
    pub cooldown_ticks: u32,
    /// Projectile speed relative to the ship (m/s).
    pub muzzle_speed: f32,
    /// Damage of a shot to a shield with charge left.
    pub shield_damage: f32,
    /// Damage of a shot to everything else: ships' parts, rocks, hazards.
    pub hull_damage: f32,
    /// Impulse pushing the ship backwards per shot (N·s).
    pub recoil_impulse: f32,
    /// Impulse applied to whatever is hit (N·s).
    pub hit_impulse: f32,
    pub lifetime_ticks: u32,
    /// Distance from the ship centre where projectiles spawn: just past the electrodes.
    pub muzzle_offset: f32,
}

impl Default for IonCannonConfig {
    fn default() -> Self {
        Self {
            cooldown_ticks: 48,
            muzzle_speed: 55.0,
            // The third hit breaks a full shield (100), 1.5 s after the first.
            shield_damage: 34.0,
            // A medium ship's main parts (40) would take 20 hits.
            hull_damage: 2.0,
            recoil_impulse: 200.0,
            hit_impulse: 500.0,
            // About 55 m out (from a still ship).
            lifetime_ticks: 64,
            // The electrodes end 1.5 m out (`tools/cad/kyper_cad/turrets.py`).
            muzzle_offset: 1.6,
        }
    }
}

/// Every weapon's config, for what depends on the weapon kind.
#[derive(SystemParam)]
pub struct WeaponConfigs<'w> {
    pub mining_laser: Res<'w, MiningLaserConfig>,
    pub cannon: Res<'w, CannonConfig>,
    pub charge_cannon: Res<'w, ChargeCannonConfig>,
    pub grenade_launcher: Res<'w, GrenadeLauncherConfig>,
    pub ion_cannon: Res<'w, IonCannonConfig>,
}

impl WeaponConfigs<'_> {
    /// How long (s) a `kind`'s shot takes to fly `distance` (m), relative to the ship: what
    /// to lead by. The mining laser's beam is there at once.
    pub fn flight_time(&self, kind: WeaponKind, distance: f32) -> f32 {
        let muzzle_speed = match kind {
            WeaponKind::MiningLaser => return 0.0,
            WeaponKind::Cannon => self.cannon.muzzle_speed,
            WeaponKind::ChargeCannon => self.charge_cannon.muzzle_speed,
            WeaponKind::GrenadeLauncher => self.grenade_launcher.muzzle_speed,
            WeaponKind::IonCannon => self.ion_cannon.muzzle_speed,
        };
        distance / muzzle_speed
    }

    /// How far (m) a `kind` reaches from the muzzle, relative to the ship.
    pub fn range(&self, kind: WeaponKind) -> f32 {
        let reach = |muzzle_speed: f32, lifetime_ticks: u32| {
            muzzle_speed * lifetime_ticks as f32 / crate::TICK_HZ as f32
        };
        match kind {
            WeaponKind::MiningLaser => self.mining_laser.range,
            WeaponKind::Cannon => reach(self.cannon.muzzle_speed, self.cannon.lifetime_ticks),
            WeaponKind::ChargeCannon => reach(
                self.charge_cannon.muzzle_speed,
                self.charge_cannon.lifetime_ticks,
            ),
            WeaponKind::GrenadeLauncher => reach(
                self.grenade_launcher.muzzle_speed,
                self.grenade_launcher.lifetime_ticks,
            ),
            WeaponKind::IonCannon => {
                reach(self.ion_cannon.muzzle_speed, self.ion_cannon.lifetime_ticks)
            }
        }
    }

    /// Distance from the ship centre where a `kind`'s shots spawn, at the end of its barrel.
    pub fn muzzle_offset(&self, kind: WeaponKind) -> f32 {
        match kind {
            WeaponKind::MiningLaser => self.mining_laser.muzzle_offset,
            WeaponKind::Cannon => self.cannon.muzzle_offset,
            WeaponKind::ChargeCannon => self.charge_cannon.muzzle_offset,
            WeaponKind::GrenadeLauncher => self.grenade_launcher.muzzle_offset,
            WeaponKind::IonCannon => self.ion_cannon.muzzle_offset,
        }
    }

    /// Damage per second a `kind` keeps up on a `surface` for as long as its trigger follows
    /// [`WeaponConfigs::sustained_trigger`] and every shot lands.
    pub fn sustained_damage_rate(&self, kind: WeaponKind, surface: HitSurface) -> f32 {
        let per_second = |ticks: u32| crate::TICK_HZ as f32 / ticks.max(1) as f32;
        match kind {
            WeaponKind::MiningLaser => self.mining_laser.damage_per_second(surface),
            // As fast as it cools, or as the cooldown allows if that is slower.
            WeaponKind::Cannon => {
                let cannon = &self.cannon;
                let shots = per_second(cannon.cooldown_ticks)
                    .min(cannon.cooling_per_second / cannon.heat_per_shot);
                cannon.damage * shots
            }
            WeaponKind::ChargeCannon => {
                let charge_cannon = &self.charge_cannon;
                charge_cannon.max_damage
                    * per_second(charge_cannon.full_charge_ticks + charge_cannon.cooldown_ticks)
            }
            WeaponKind::GrenadeLauncher => {
                self.grenade_launcher.blast.damage
                    * per_second(self.grenade_launcher.cooldown_ticks)
            }
            WeaponKind::IonCannon => {
                let damage = match surface {
                    HitSurface::Shield => self.ion_cannon.shield_damage,
                    HitSurface::Hull | HitSurface::Rock => self.ion_cannon.hull_damage,
                };
                damage * per_second(self.ion_cannon.cooldown_ticks)
            }
        }
    }

    /// Whether to hold the trigger of `weapon` at `tick` for its sustained damage rate, while
    /// it is `on_target`: the cannon short of overheating, the charge cannon until fully
    /// charged.
    pub fn sustained_trigger(&self, weapon: &Weapon, on_target: bool, tick: u64) -> bool {
        self.destroying_trigger(weapon, f32::INFINITY, on_target, tick)
    }

    /// Like [`WeaponConfigs::sustained_trigger`], at an unshielded target with `health` left:
    /// the charge cannon charges no longer than it takes to destroy it with one shot.
    pub fn destroying_trigger(
        &self,
        weapon: &Weapon,
        health: f32,
        on_target: bool,
        tick: u64,
    ) -> bool {
        match weapon {
            Weapon::MiningLaser(_) => on_target,
            Weapon::Cannon(cannon) => match cannon.heat {
                Heat::Firing(level) => on_target && level + self.cannon.heat_per_shot < 1.0,
                Heat::Overheated { .. } => false,
            },
            // Charge whenever it can, and let go once charged enough and on target.
            Weapon::ChargeCannon(charge_cannon) => match charge_cannon.charge {
                Charge::Idle => true,
                Charge::Charging { since_tick } => {
                    let charge = self.charge_cannon.charge(since_tick, tick);
                    !on_target || charge < 1.0 && self.charge_cannon.damage(charge) < health
                }
            },
            Weapon::GrenadeLauncher(_) | Weapon::IonCannon(_) => on_target,
        }
    }
}

/// What a weapon slot can hold, and what a weapon pickup carries.
#[derive(
    Reflect, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub enum WeaponKind {
    MiningLaser,
    Cannon,
    ChargeCannon,
    GrenadeLauncher,
    IonCannon,
}

impl WeaponKind {
    pub const ALL: [WeaponKind; 5] = [
        WeaponKind::MiningLaser,
        WeaponKind::Cannon,
        WeaponKind::ChargeCannon,
        WeaponKind::GrenadeLauncher,
        WeaponKind::IonCannon,
    ];
}

/// A weapon in a slot, with its state.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Weapon {
    MiningLaser(MiningLaser),
    Cannon(Cannon),
    ChargeCannon(ChargeCannon),
    GrenadeLauncher(GrenadeLauncher),
    IonCannon(IonCannon),
}

impl Weapon {
    pub fn new(kind: WeaponKind) -> Self {
        match kind {
            WeaponKind::MiningLaser => Self::MiningLaser(MiningLaser),
            WeaponKind::Cannon => Self::Cannon(Cannon::default()),
            WeaponKind::ChargeCannon => Self::ChargeCannon(ChargeCannon::default()),
            WeaponKind::GrenadeLauncher => Self::GrenadeLauncher(GrenadeLauncher::default()),
            WeaponKind::IonCannon => Self::IonCannon(IonCannon::default()),
        }
    }

    pub fn kind(&self) -> WeaponKind {
        match self {
            Self::MiningLaser(_) => WeaponKind::MiningLaser,
            Self::Cannon(_) => WeaponKind::Cannon,
            Self::ChargeCannon(_) => WeaponKind::ChargeCannon,
            Self::GrenadeLauncher(_) => WeaponKind::GrenadeLauncher,
            Self::IonCannon(_) => WeaponKind::IonCannon,
        }
    }
}

/// The mining laser has no state of its own: its beam is on while the trigger is held.
#[derive(Reflect, Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MiningLaser;

#[derive(Reflect, Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Cannon {
    pub next_fire_tick: u64,
    pub heat: Heat,
}

/// How hot the cannon is.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Heat {
    /// It fires, `0..1` of the way to overheating, and cools down.
    Firing(f32),
    /// Locked until `until_tick`, then cold again.
    Overheated { until_tick: u64 },
}

impl Default for Heat {
    fn default() -> Self {
        Self::Firing(0.0)
    }
}

#[derive(Reflect, Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ChargeCannon {
    pub next_fire_tick: u64,
    pub charge: Charge,
}

/// Whether the charge cannon is charging.
#[derive(Reflect, Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Charge {
    #[default]
    Idle,
    /// Charging since `since_tick`, for as long as the trigger is held.
    Charging { since_tick: u64 },
}

#[derive(Reflect, Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GrenadeLauncher {
    pub next_fire_tick: u64,
}

#[derive(Reflect, Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct IonCannon {
    pub next_fire_tick: u64,
}

/// A ship's fitted weapon, which the trigger fires.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
pub struct Weapons {
    fitted: Weapon,
    readiness: WeaponReadiness,
}

/// Whether the fitted weapon can fire, or is still being swapped in.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WeaponReadiness {
    Ready,
    /// Just equipped: it can't fire before `ready_tick`.
    Equipping {
        ready_tick: u64,
    },
}

/// The free loadout's weapon.
impl Default for Weapons {
    fn default() -> Self {
        Self::new(Loadout::FREE_WEAPON)
    }
}

impl Weapons {
    pub fn new(kind: WeaponKind) -> Self {
        Self {
            fitted: Weapon::new(kind),
            readiness: WeaponReadiness::Ready,
        }
    }

    pub fn readiness(&self) -> WeaponReadiness {
        self.readiness
    }

    pub fn is_ready(&self) -> bool {
        self.readiness == WeaponReadiness::Ready
    }

    /// The weapon the trigger fires.
    pub fn active(&self) -> &Weapon {
        &self.fitted
    }

    pub fn active_mut(&mut self) -> &mut Weapon {
        &mut self.fitted
    }

    pub fn fitted(&self) -> WeaponKind {
        self.fitted.kind()
    }

    /// Fits a `kind`, fresh and ready, in place of what was fitted.
    pub fn fit(&mut self, kind: WeaponKind) {
        *self = Self::new(kind);
    }

    /// Whether the mining laser's beam is on: it is the fitted weapon, ready, and `input`
    /// holds the trigger. For a ship that is in play.
    pub fn fires_mining_laser(&self, input: &ShipInput) -> bool {
        input.fire && self.is_ready() && matches!(self.fitted, Weapon::MiningLaser(_))
    }
}

/// Equipping a spare weapon from the hold fits it, and the fitted one goes into the hold
/// in its place. The weapon swapped in starts fresh (cold, uncharged, loaded), but can't
/// fire for `InventoryConfig::equip_ticks`. Predicted like firing.
pub(crate) fn equip_weapons(
    tick: Res<SimTick>,
    config: Res<InventoryConfig>,
    mut ships: Query<
        (
            &ShipInput,
            &PreviousShipInput,
            Option<&mut Hold>,
            &mut Weapons,
        ),
        (With<Ship>, Without<ShipInactive>),
    >,
) {
    for (input, previous, hold, mut weapons) in &mut ships {
        if let WeaponReadiness::Equipping { ready_tick } = weapons.readiness
            && tick.0 >= ready_tick
        {
            weapons.readiness = WeaponReadiness::Ready;
        }
        let Some(InventoryAction::Equip(kind)) = input.pressed_inventory(previous) else {
            continue;
        };
        let mut fitted = weapons.fitted();
        if kind == fitted || !hold.is_none_or(|mut hold| hold.swap_weapon(&mut fitted, kind)) {
            continue;
        }
        *weapons = Weapons {
            fitted: Weapon::new(kind),
            readiness: WeaponReadiness::Equipping {
                ready_tick: tick.0 + config.equip_ticks as u64,
            },
        };
    }
}

/// A shot in flight. `shooter` and `fired_tick` identify it: a shooter fires at most once
/// per tick, and both are the same wherever the shot is simulated (server, predicting clients,
/// a rollback replaying the tick).
#[derive(Component, Reflect, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[require(DespawnOnExit<MatchState> = DespawnOnExit(MatchState::Running))]
pub struct Projectile {
    #[entities]
    pub shooter: Entity,
    pub fired_tick: u64,
    pub expires_tick: u64,
    pub kind: ProjectileKind,
    pub payload: Payload,
}

/// What a projectile does.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Payload {
    /// Damages and pushes (N·s) what it hits; gone when it runs out.
    Impact { damage: f32, impulse: f32 },
    /// Like `Impact`, but its damage depends on whether it strikes a shield with charge left,
    /// and it slows the engines of a ship without one ([`DamageKind::Ion`]).
    Ion {
        shield_damage: f32,
        hull_damage: f32,
        impulse: f32,
    },
    /// Goes off where it hits and where it runs out.
    Burst(Burst),
}

impl Payload {
    /// The same payload dealing `factor` of its damage.
    pub fn with_damage_scaled(self, factor: f32) -> Self {
        match self {
            Payload::Impact { damage, impulse } => Payload::Impact {
                damage: damage * factor,
                impulse,
            },
            Payload::Ion {
                shield_damage,
                hull_damage,
                impulse,
            } => Payload::Ion {
                shield_damage: shield_damage * factor,
                hull_damage: hull_damage * factor,
                impulse,
            },
            Payload::Burst(Burst::Blast(blast)) => Payload::Burst(Burst::Blast(Blast {
                damage: blast.damage * factor,
                ..blast
            })),
            Payload::Burst(Burst::Emp(_)) => self,
        }
    }
}

#[derive(Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum ProjectileKind {
    /// The cannon's (and sentries') bolt.
    Bolt,
    /// A charge cannon's shot, `charge` (`0..=1`) of the way to full.
    Charged { charge: f32 },
    /// A grenade launcher's shell.
    Shell,
    /// An ion cannon's shot.
    Ion,
    /// A rocket, an item (`crate::rocket`): speeds up as it flies.
    Rocket,
    /// A rocket that disables ships instead of hurting them.
    EmpRocket,
}

/// What fired a shot: the gun, or an item (a rocket). A ship can do both in the same tick,
/// so this tells apart the shots its shooter fired that tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShotSource {
    Gun,
    Item,
}

impl ProjectileKind {
    pub fn source(self) -> ShotSource {
        match self {
            ProjectileKind::Bolt
            | ProjectileKind::Charged { .. }
            | ProjectileKind::Shell
            | ProjectileKind::Ion => ShotSource::Gun,
            ProjectileKind::Rocket | ProjectileKind::EmpRocket => ShotSource::Item,
        }
    }
}

/// Where a projectile landed, at its `Position`. Left by the authoritative sim only, so a
/// hit is shown once however often a client's prediction replays it.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[component(map_entities)]
#[require(DespawnOnExit<MatchState> = DespawnOnExit(MatchState::Running))]
pub struct ProjectileHit {
    /// What it hit.
    pub target: Entity,
    pub surface: HitSurface,
    /// The way the shot flew.
    pub direction: Dir2,
    pub kind: ProjectileKind,
    /// Despawned at this tick.
    pub until_tick: u64,
}

impl MapEntities for ProjectileHit {
    fn map_entities<M: EntityMapper>(&mut self, mapper: &mut M) {
        self.target = mapper.get_mapped(self.target);
    }
}

/// What took a hit.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HitSurface {
    /// A shield with charge left, which takes every hit, the one that empties it too.
    Shield,
    /// Anything built: a ship whose shield is empty, derelicts, hazards, canisters,
    /// transports.
    Hull,
    /// An asteroid.
    Rock,
}

impl HitSurface {
    /// What a body takes a hit on: its `shield` while it has charge, else rock if it is an
    /// asteroid, else its hull.
    pub fn of(shield: Option<&Shield>, is_asteroid: bool) -> Self {
        match shield {
            Some(shield) if !shield.is_broken() => HitSurface::Shield,
            _ if is_asteroid => HitSurface::Rock,
            _ => HitSurface::Hull,
        }
    }
}

/// A shot hit something or ran out of time. The authoritative side despawns it. A networked
/// client leaves that to the netcode, which keeps the shot around in case a rollback replays
/// the tick and the shot flies on.
#[derive(EntityEvent, Debug)]
pub struct ShotEnded {
    pub entity: Entity,
}

pub(crate) fn plugin(app: &mut App) {
    app.add_observer(despawn_ended_shot)
        .register_type::<MiningLaserConfig>()
        .register_type::<CannonConfig>()
        .register_type::<ChargeCannonConfig>()
        .register_type::<GrenadeLauncherConfig>()
        .register_type::<IonCannonConfig>()
        .register_type::<Weapons>()
        .register_type::<Projectile>()
        .register_type::<ProjectileHit>()
        .init_resource::<MiningLaserConfig>()
        .init_resource::<CannonConfig>()
        .init_resource::<ChargeCannonConfig>()
        .init_resource::<GrenadeLauncherConfig>()
        .init_resource::<IonCannonConfig>()
        .add_systems(
            FixedUpdate,
            (equip_weapons, fire_weapons)
                .chain()
                .in_set(SimSet::Control)
                .after(crate::ship::turn_turrets),
        )
        .add_systems(
            FixedUpdate,
            (expire_projectile_hits, projectile_hits, fire_mining_lasers)
                .chain()
                .in_set(SimSet::Projectiles),
        );
}

/// A shot leaving the barrel.
struct Shot {
    projectile: Projectile,
    muzzle_speed: f32,
    recoil: f32,
}

pub(crate) fn fire_weapons(
    mut commands: Commands,
    tick: Res<SimTick>,
    configs: WeaponConfigs,
    mut ships: Query<
        (
            Entity,
            &ShipInput,
            &Turret,
            &mut Weapons,
            Forces,
            Option<&GuardShip>,
            &ShipControls,
        ),
        (With<Ship>, Without<ShipInactive>),
    >,
) {
    for (entity, input, turret, mut weapons, mut forces, guard, controls) in &mut ships {
        // A weapon being swapped in doesn't fire, but cools and settles as if let go.
        let trigger = input.fire && weapons.is_ready();
        // Only touch `Weapons` when something changes, so it isn't re-sent every tick.
        let mut weapon = *weapons.active();
        // An EMP lets go of the trigger; the charge fizzles out instead of firing.
        if let (ShipControls::Disabled { .. }, Weapon::ChargeCannon(cannon)) =
            (controls, &mut weapon)
        {
            cannon.charge = Charge::Idle;
        }
        let shot = match &mut weapon {
            // Its beam acts in `fire_mining_lasers`.
            Weapon::MiningLaser(_) => None,
            Weapon::Cannon(cannon) => fire_cannon(cannon, trigger, *tick, &configs.cannon, entity),
            Weapon::ChargeCannon(cannon) => {
                fire_charge_cannon(cannon, trigger, *tick, &configs.charge_cannon, entity)
            }
            Weapon::GrenadeLauncher(launcher) => {
                fire_grenade_launcher(launcher, trigger, *tick, &configs.grenade_launcher, entity)
            }
            Weapon::IonCannon(cannon) => {
                fire_ion_cannon(cannon, trigger, *tick, &configs.ion_cannon, entity)
            }
        };
        if weapon != *weapons.active() {
            *weapons.active_mut() = weapon;
        }
        let Some(mut shot) = shot else { continue };
        shot.projectile.payload = shot.projectile.payload.with_damage_scaled(firepower(guard));

        // The gun sits on the turret; the recoil pushes the whole body (through its centre,
        // so it doesn't spin the hull).
        let barrel = turret.direction();
        let position = forces.position() + barrel * configs.muzzle_offset(weapon.kind());
        let velocity = forces.linear_velocity() + barrel * shot.muzzle_speed;
        spawn_projectile(&mut commands, shot.projectile, position, velocity);
        forces.apply_linear_impulse(-barrel * shot.recoil);
    }
}

/// Cools the cannon and fires it while the trigger is held, unless it is overheated or
/// between shots.
fn fire_cannon(
    cannon: &mut Cannon,
    trigger: bool,
    tick: SimTick,
    config: &CannonConfig,
    shooter: Entity,
) -> Option<Shot> {
    cannon.heat = match cannon.heat {
        Heat::Overheated { until_tick } if tick.0 >= until_tick => Heat::Firing(0.0),
        Heat::Overheated { until_tick } => Heat::Overheated { until_tick },
        Heat::Firing(level) => {
            Heat::Firing((level - config.cooling_per_second / crate::TICK_HZ as f32).max(0.0))
        }
    };
    let Heat::Firing(level) = cannon.heat else {
        return None;
    };
    if !trigger || tick.0 < cannon.next_fire_tick {
        return None;
    }
    cannon.next_fire_tick = tick.0 + config.cooldown_ticks as u64;
    let level = level + config.heat_per_shot;
    cannon.heat = if level >= 1.0 {
        Heat::Overheated {
            until_tick: tick.0 + config.overheat_ticks as u64,
        }
    } else {
        Heat::Firing(level)
    };
    Some(Shot {
        projectile: config.bolt(shooter, tick),
        muzzle_speed: config.muzzle_speed,
        recoil: config.recoil_impulse,
    })
}

/// Starts charging when the trigger is pulled, and fires when it is let go or has been
/// held for `longest_hold_ticks`.
fn fire_charge_cannon(
    cannon: &mut ChargeCannon,
    trigger: bool,
    tick: SimTick,
    config: &ChargeCannonConfig,
    shooter: Entity,
) -> Option<Shot> {
    match cannon.charge {
        Charge::Idle => {
            if trigger && tick.0 >= cannon.next_fire_tick {
                cannon.charge = Charge::Charging { since_tick: tick.0 };
            }
            None
        }
        Charge::Charging { since_tick } => {
            let held_out = tick.0 >= since_tick + config.longest_hold_ticks as u64;
            if trigger && !held_out {
                return None;
            }
            cannon.charge = Charge::Idle;
            cannon.next_fire_tick = tick.0 + config.cooldown_ticks as u64;
            let charge = config.charge(since_tick, tick.0);
            Some(Shot {
                projectile: Projectile {
                    shooter,
                    fired_tick: tick.0,
                    expires_tick: tick.0 + config.lifetime_ticks as u64,
                    kind: ProjectileKind::Charged { charge },
                    payload: Payload::Impact {
                        damage: config.damage(charge),
                        impulse: config.hit_impulse * charge,
                    },
                },
                muzzle_speed: config.muzzle_speed,
                recoil: config.recoil_impulse * charge,
            })
        }
    }
}

/// Fires a shell while the trigger is held, one every `cooldown_ticks`.
fn fire_grenade_launcher(
    launcher: &mut GrenadeLauncher,
    trigger: bool,
    tick: SimTick,
    config: &GrenadeLauncherConfig,
    shooter: Entity,
) -> Option<Shot> {
    if !trigger || tick.0 < launcher.next_fire_tick {
        return None;
    }
    launcher.next_fire_tick = tick.0 + config.cooldown_ticks as u64;
    Some(Shot {
        projectile: Projectile {
            shooter,
            fired_tick: tick.0,
            expires_tick: tick.0 + config.lifetime_ticks as u64,
            kind: ProjectileKind::Shell,
            payload: Payload::Burst(Burst::Blast(config.blast)),
        },
        muzzle_speed: config.muzzle_speed,
        recoil: config.recoil_impulse,
    })
}

/// Fires a shot while the trigger is held, one every `cooldown_ticks`.
fn fire_ion_cannon(
    cannon: &mut IonCannon,
    trigger: bool,
    tick: SimTick,
    config: &IonCannonConfig,
    shooter: Entity,
) -> Option<Shot> {
    if !trigger || tick.0 < cannon.next_fire_tick {
        return None;
    }
    cannon.next_fire_tick = tick.0 + config.cooldown_ticks as u64;
    Some(Shot {
        projectile: Projectile {
            shooter,
            fired_tick: tick.0,
            expires_tick: tick.0 + config.lifetime_ticks as u64,
            kind: ProjectileKind::Ion,
            payload: Payload::Ion {
                shield_damage: config.shield_damage,
                hull_damage: config.hull_damage,
                impulse: config.hit_impulse,
            },
        },
        muzzle_speed: config.muzzle_speed,
        recoil: config.recoil_impulse,
    })
}

/// A shell explodes this far (m) in front of what it hit, so the surface it struck doesn't
/// count as cover from its own blast for what is behind it.
const SHELL_BLAST_STANDOFF: f32 = 0.1;

/// Spawns `projectile` at `position`, flying at `velocity`. Its shooter can't hit it.
pub(crate) fn spawn_projectile(
    commands: &mut Commands,
    projectile: Projectile,
    position: Vec2,
    velocity: Vec2,
) {
    let angle = Vec2::Y.angle_to(velocity);
    commands.spawn((
        Name::new("Projectile"),
        projectile,
        RigidBody::Kinematic,
        LinearVelocity(velocity),
        Position(position),
        Rotation::radians(angle),
        Transform::from_translation(position.extend(0.0))
            .with_rotation(Quat::from_rotation_z(angle)),
    ));
}

pub(crate) fn projectile_hits(
    mut commands: Commands,
    tick: Res<SimTick>,
    time: Res<Time>,
    role: Res<SimRole>,
    spatial: SpatialQuery,
    projectiles: Query<(Entity, &Projectile, &Position, &LinearVelocity)>,
    mut bodies: Query<(&RigidBody, Forces), Without<Projectile>>,
    surfaces: Query<(Option<&Shield>, Has<Asteroid>)>,
    mut damage: MessageWriter<Damage>,
) {
    let dt = time.delta_secs();
    for (entity, projectile, position, velocity) in &projectiles {
        if tick.0 >= projectile.expires_tick {
            commands.trigger(ShotEnded { entity });
            if let Payload::Burst(burst) = projectile.payload
                && role.is_authoritative()
            {
                spawn_explosion(
                    &mut commands,
                    *tick,
                    burst,
                    position.0,
                    Some(projectile.shooter),
                );
            }
            continue;
        }
        let Ok(direction) = Dir2::new(velocity.0) else {
            continue;
        };
        let step = velocity.length() * dt;
        let filter = SpatialQueryFilter::from_excluded_entities([projectile.shooter]);
        let Some(hit) = spatial.cast_ray(position.0, direction, step, true, &filter) else {
            continue;
        };

        let point = position.0 + *direction * hit.distance;
        // What strikes by itself, rather than by a burst: its damage and its push.
        let mut strike = |amount: f32, kind: DamageKind, impulse: f32| {
            if let Ok((body, mut forces)) = bodies.get_mut(hit.entity)
                && body.is_dynamic()
            {
                forces.apply_linear_impulse_at_point(*direction * impulse, point);
            }
            damage.write(Damage {
                target: hit.entity,
                amount,
                kind,
                point,
                direction: *direction,
                area: HitArea::Point,
                source: Some(projectile.shooter),
            });
        };
        match projectile.payload {
            Payload::Impact { damage, impulse } => strike(damage, DamageKind::Force, impulse),
            Payload::Ion {
                shield_damage,
                hull_damage,
                impulse,
            } => strike(shield_damage, DamageKind::Ion { hull_damage }, impulse),
            // The burst does its work through `explosion::apply_blasts` and `apply_emp_pulses`.
            Payload::Burst(burst) => {
                if role.is_authoritative() {
                    let centre = point - *direction * SHELL_BLAST_STANDOFF;
                    spawn_explosion(
                        &mut commands,
                        *tick,
                        burst,
                        centre,
                        Some(projectile.shooter),
                    );
                }
            }
        }
        commands.trigger(ShotEnded { entity });
        if role.is_authoritative() {
            // The shield's charge before this tick's damage lands, so a second hit in the
            // same tick after one that empties it shows on the shield, though the hull
            // takes it. Rare enough not to matter.
            let surface = hit_surface(&surfaces, hit.entity);
            commands.spawn((
                Name::new("Projectile hit"),
                ProjectileHit {
                    target: hit.entity,
                    surface,
                    direction,
                    kind: projectile.kind,
                    until_tick: tick.0 + PROJECTILE_HIT_TICKS,
                },
                Position(point),
                Transform::from_translation(point.extend(0.0)),
            ));
        }
    }
}

/// What `target` takes a hit on: its shield's charge before this tick's damage lands.
fn hit_surface(surfaces: &Query<(Option<&Shield>, Has<Asteroid>)>, target: Entity) -> HitSurface {
    surfaces
        .get(target)
        .map_or(HitSurface::Hull, |(shield, is_asteroid)| {
            HitSurface::of(shield, is_asteroid)
        })
}

/// A mining laser's beam this tick: from the muzzle to the first body along it, or out to
/// its range.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MiningLaserBeam {
    pub start: Vec2,
    pub direction: Dir2,
    pub length: f32,
    /// What it hits at its end.
    pub target: Option<Entity>,
}

impl MiningLaserBeam {
    /// The beam of `shooter`'s laser, its ship at `position` with its turret along `barrel`.
    /// It passes through pickups, so the substances it knocks off don't block it.
    pub fn cast(
        spatial: &SpatialQuery,
        config: &MiningLaserConfig,
        pickups: &Query<(), With<Pickup>>,
        shooter: Entity,
        position: Vec2,
        barrel: Vec2,
    ) -> Self {
        let barrel = Dir2::new(barrel).unwrap_or(Dir2::Y);
        let start = position + *barrel * config.muzzle_offset;
        let filter = SpatialQueryFilter::from_excluded_entities([shooter]);
        let hit =
            spatial.cast_ray_predicate(start, barrel, config.range, true, &filter, &|entity| {
                !pickups.contains(entity)
            });
        Self {
            start,
            direction: barrel,
            length: hit.map_or(config.range, |hit| hit.distance),
            target: hit.map(|hit| hit.entity),
        }
    }

    pub fn end(&self) -> Vec2 {
        self.start + *self.direction * self.length
    }
}

/// Every ship whose mining laser's trigger is held damages what its beam hits, a tick's share
/// of the laser's rate for that surface, weaker the farther away it is.
fn fire_mining_lasers(
    spatial: SpatialQuery,
    config: Res<MiningLaserConfig>,
    ships: Query<
        (
            Entity,
            &ShipInput,
            &Turret,
            &Weapons,
            &Position,
            Option<&GuardShip>,
        ),
        (With<Ship>, Without<ShipInactive>),
    >,
    pickups: Query<(), With<Pickup>>,
    surfaces: Query<(Option<&Shield>, Has<Asteroid>)>,
    mut damage: MessageWriter<Damage>,
) {
    for (ship, input, turret, weapons, position, guard) in &ships {
        if !weapons.fires_mining_laser(input) {
            continue;
        }
        let beam = MiningLaserBeam::cast(
            &spatial,
            &config,
            &pickups,
            ship,
            position.0,
            turret.direction(),
        );
        let Some(target) = beam.target else { continue };
        let surface = hit_surface(&surfaces, target);
        damage.write(Damage {
            target,
            amount: config.damage_per_second(surface)
                * config.strength(beam.length)
                * firepower(guard)
                / crate::TICK_HZ as f32,
            kind: DamageKind::Force,
            point: beam.end(),
            direction: *beam.direction,
            area: HitArea::Point,
            source: Some(ship),
        });
    }
}

fn expire_projectile_hits(
    mut commands: Commands,
    tick: Res<SimTick>,
    hits: Query<(Entity, &ProjectileHit)>,
) {
    for (entity, hit) in &hits {
        if tick.0 >= hit.until_tick {
            commands.entity(entity).despawn();
        }
    }
}

fn despawn_ended_shot(ended: On<ShotEnded>, role: Res<SimRole>, mut commands: Commands) {
    if role.is_authoritative() {
        commands.entity(ended.entity).despawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHOOTER: Entity = Entity::PLACEHOLDER;

    /// Holds the cannon's trigger for `ticks` ticks from `start`, returning the ticks it
    /// fired on.
    fn hold_cannon(cannon: &mut Cannon, config: &CannonConfig, start: u64, ticks: u64) -> Vec<u64> {
        (start..start + ticks)
            .filter(|&tick| fire_cannon(cannon, true, SimTick(tick), config, SHOOTER).is_some())
            .collect()
    }

    #[test]
    fn the_mining_laser_is_full_strength_up_close_and_fades_out_at_its_range() {
        let laser = MiningLaserConfig::default();
        assert_eq!(laser.strength(0.0), 1.0);
        assert_eq!(laser.strength(laser.full_strength_range), 1.0);
        assert_eq!(laser.strength(laser.range), 0.0);
        let middle = laser.strength((laser.full_strength_range + laser.range) / 2.0);
        assert!(
            (middle - 0.5).abs() < 1e-5,
            "halfway through the fade: {middle}"
        );
        let samples: Vec<f32> = (0..=48)
            .map(|step| laser.strength(step as f32 * 0.5))
            .collect();
        assert!(
            samples.windows(2).all(|pair| pair[1] <= pair[0]),
            "never stronger farther away: {samples:?}"
        );
    }

    #[test]
    fn holding_the_cannon_overheats_it_after_a_few_shots() {
        let config = CannonConfig::default();
        let mut cannon = Cannon::default();
        let shots = hold_cannon(&mut cannon, &config, 0, 64);
        assert_eq!(
            shots.len(),
            5,
            "five shots, the last overheating it: {shots:?}"
        );
        let Heat::Overheated { until_tick } = cannon.heat else {
            panic!("overheated: {:?}", cannon.heat)
        };
        assert!(
            hold_cannon(&mut cannon, &config, 64, until_tick - 64).is_empty(),
            "locked while overheated"
        );
        assert_eq!(
            hold_cannon(&mut cannon, &config, until_tick, 1),
            vec![until_tick],
            "fires again once cooled"
        );
    }

    #[test]
    fn tapping_the_cannon_never_overheats_it() {
        let config = CannonConfig::default();
        let mut cannon = Cannon::default();
        let mut shots = 0;
        // Two shots a second for ten seconds.
        for tick in 0..640 {
            let trigger = tick % 32 == 0;
            shots += usize::from(
                fire_cannon(&mut cannon, trigger, SimTick(tick), &config, SHOOTER).is_some(),
            );
        }
        assert_eq!(shots, 20);
        assert!(
            matches!(cannon.heat, Heat::Firing(_)),
            "still firing: {:?}",
            cannon.heat
        );
    }

    /// Holds the charge cannon's trigger for `ticks` ticks, then lets go: the shot it fired.
    fn charge_and_release(config: &ChargeCannonConfig, ticks: u64) -> Projectile {
        let mut cannon = ChargeCannon::default();
        for tick in 0..ticks {
            if let Some(shot) =
                fire_charge_cannon(&mut cannon, true, SimTick(tick), config, SHOOTER)
            {
                return shot.projectile;
            }
        }
        fire_charge_cannon(&mut cannon, false, SimTick(ticks), config, SHOOTER)
            .expect("letting go fires")
            .projectile
    }

    #[test]
    fn the_longer_it_charges_the_harder_it_hits() {
        let config = ChargeCannonConfig::default();
        let tap = charge_and_release(&config, 1);
        let half = charge_and_release(&config, config.full_charge_ticks as u64 / 2);
        let full = charge_and_release(&config, config.full_charge_ticks as u64);
        let damage = |shot: &Projectile| match shot.payload {
            Payload::Impact { damage, .. } => damage,
            Payload::Ion { .. } => panic!("a charged shot is no ion shot"),
            Payload::Burst(_) => panic!("a charged shot doesn't explode"),
        };
        let (tap, half, full_damage) = (damage(&tap), damage(&half), damage(&full));
        assert!(
            tap < half && half < full_damage,
            "{tap} {half} {full_damage}"
        );
        assert!((tap - config.min_damage).abs() < 1.0);
        assert_eq!(full_damage, config.max_damage);
        assert_eq!(full.kind, ProjectileKind::Charged { charge: 1.0 });
    }

    #[test]
    fn the_charge_cannon_fires_by_itself_when_held_too_long() {
        let config = ChargeCannonConfig::default();
        let mut cannon = ChargeCannon::default();
        let fired: Vec<u64> = (0..config.longest_hold_ticks as u64 + 10)
            .filter(|&tick| {
                fire_charge_cannon(&mut cannon, true, SimTick(tick), &config, SHOOTER).is_some()
            })
            .collect();
        assert_eq!(fired, vec![config.longest_hold_ticks as u64]);
        assert_eq!(
            cannon.charge,
            Charge::Idle,
            "and doesn't charge again before the cooldown"
        );
    }

    #[test]
    fn the_grenade_launcher_fires_slowly_while_held() {
        let config = GrenadeLauncherConfig::default();
        let mut launcher = GrenadeLauncher::default();
        let fired: Vec<u64> = (0..200)
            .filter(|&tick| {
                fire_grenade_launcher(&mut launcher, true, SimTick(tick), &config, SHOOTER)
                    .is_some()
            })
            .collect();
        let cooldown = config.cooldown_ticks as u64;
        assert_eq!(fired, vec![0, cooldown, 2 * cooldown]);
    }
}
