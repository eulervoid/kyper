//! How a pilot moves in a fight (PLAN §8): how far it stays from its enemy, how it circles
//! and weaves there, and how it gets out of the way of a blast it sees coming.

use avian2d::prelude::*;
use bevy::prelude::*;
use rand::RngExt;

use super::AiConfig;
use super::steering::FlightCourse;
use crate::arena::{ArenaConfig, ArenaPart};
use crate::explosion::Burst;
use crate::health::Shield;
use crate::input::Steering;
use crate::rng::SimRng;
use crate::rocket::RocketConfig;
use crate::ship_end::ShipEndConfig;
use crate::weapon::{
    Charge, Heat, HitSurface, Payload, Projectile, ProjectileKind, Weapon, WeaponConfigs,
    WeaponKind, Weapons,
};
use crate::{SimTick, TICK_HZ};

/// Fights the way pilots did before they moved in fights: flies to a fixed distance and
/// stays there, dodges nothing, never takes cover, and flees for as long as it sees the
/// enemy. For tests only, as the opponent to measure the others against.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct StationaryFighter;

/// Which way a pilot circles its enemy, until it turns round again.
#[derive(Reflect, Debug, Default, Clone, Copy, PartialEq)]
pub struct Weave {
    pub direction: CircleDirection,
    pub until_tick: u64,
}

#[derive(Reflect, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum CircleDirection {
    #[default]
    Clockwise,
    CounterClockwise,
}

impl CircleDirection {
    fn reversed(self) -> Self {
        match self {
            Self::Clockwise => Self::CounterClockwise,
            Self::CounterClockwise => Self::Clockwise,
        }
    }

    /// The way it leads round something `offset` away.
    fn around(self, offset: Vec2) -> Vec2 {
        let left = offset.normalize_or(Vec2::X).perp();
        match self {
            Self::Clockwise => left,
            Self::CounterClockwise => -left,
        }
    }
}

impl Weave {
    /// Turns round once its time is up, and draws how long it goes that way: shorter
    /// (`jinking`) under a charging gun, whose shot is too fast to dodge once it is fired.
    pub(super) fn advance(
        &mut self,
        tick: SimTick,
        jinking: bool,
        config: &AiConfig,
        rng: &mut SimRng,
    ) {
        if tick.0 < self.until_tick {
            return;
        }
        let longest = if jinking {
            config.weave_ticks.midpoint(config.shortest_weave_ticks)
        } else {
            config.weave_ticks
        };
        *self = Self {
            direction: self.direction.reversed(),
            until_tick: tick.0
                + rng.random_range(
                    config.shortest_weave_ticks..=longest.max(config.shortest_weave_ticks),
                ) as u64,
        };
    }
}

/// Whether `weapon` is a charge cannon that has been charging for at least `after_ticks`.
pub(super) fn is_charging(weapon: &Weapon, tick: SimTick, after_ticks: u32) -> bool {
    match weapon {
        Weapon::ChargeCannon(cannon) => match cannon.charge {
            Charge::Charging { since_tick } => tick.0 >= since_tick + after_ticks as u64,
            Charge::Idle => false,
        },
        Weapon::MiningLaser(_)
        | Weapon::Cannon(_)
        | Weapon::GrenadeLauncher(_)
        | Weapon::IonCannon(_) => false,
    }
}

/// Whether to hold the trigger of `weapon` in a fight at `tick`, from `fire_from_tick` on, once
/// the pilot has reacted. Guns fire in bursts; the charge cannon charges fully for every shot,
/// which is pause enough; the laser burns without a pause for as long as it is `on_target`.
pub(crate) fn fight_trigger(
    weapon: &Weapon,
    on_target: bool,
    fire_from_tick: u64,
    tick: SimTick,
    configs: &WeaponConfigs,
    config: &AiConfig,
) -> bool {
    let since = tick.0.checked_sub(fire_from_tick);
    match weapon {
        Weapon::MiningLaser(_) => on_target && since.is_some(),
        Weapon::ChargeCannon(_) => {
            let reacted = since.is_some();
            // It keeps a charge begun at another enemy: letting go would waste it.
            (reacted || is_charging(weapon, tick, 0))
                && configs.sustained_trigger(weapon, reacted && on_target, tick.0)
        }
        Weapon::Cannon(_) | Weapon::GrenadeLauncher(_) | Weapon::IonCannon(_) => {
            let burst_cycle = (config.burst_ticks + config.burst_pause_ticks).max(1) as u64;
            on_target && since.is_some_and(|since| since % burst_cycle < config.burst_ticks as u64)
        }
    }
}

/// The most damage a hit of a careful finish does ([`super::Finish::Careful`]).
pub(super) fn careful_damage(ship_ends: &ShipEndConfig, config: &AiConfig) -> f32 {
    ship_ends.explosive_damage * config.careful_damage_share
}

/// The damage per second `weapon` keeps up on a ship's parts with hits of `careful_damage` at
/// most; `None` for one whose every hit does more or is a blast.
pub(super) fn careful_damage_rate(
    weapon: WeaponKind,
    careful_damage: f32,
    configs: &WeaponConfigs,
) -> Option<f32> {
    match weapon {
        // An ion shot never blows a ship up.
        WeaponKind::MiningLaser | WeaponKind::IonCannon => {
            Some(configs.sustained_damage_rate(weapon, HitSurface::Hull))
        }
        WeaponKind::Cannon => (configs.cannon.damage <= careful_damage)
            .then(|| configs.sustained_damage_rate(weapon, HitSurface::Hull)),
        WeaponKind::ChargeCannon => {
            let cannon = &configs.charge_cannon;
            let damage = careful_damage.min(cannon.max_damage);
            let ticks = cannon.ticks_to_charge(damage) + cannon.cooldown_ticks;
            (cannon.min_damage <= careful_damage)
                .then(|| damage * TICK_HZ as f32 / ticks.max(1) as f32)
        }
        WeaponKind::GrenadeLauncher => None,
    }
}

/// Like [`fight_trigger`], for a careful finish: a charge cannon lets go once charged for
/// `careful_damage` and `on_target`, and rather misses than charge on to `explosive_damage`.
/// A grenade launcher stays silent.
pub(super) fn careful_trigger(
    weapon: &Weapon,
    on_target: bool,
    fire_from_tick: u64,
    tick: SimTick,
    configs: &WeaponConfigs,
    config: &AiConfig,
    ship_ends: &ShipEndConfig,
) -> bool {
    match weapon {
        Weapon::MiningLaser(_) | Weapon::Cannon(_) | Weapon::IonCannon(_) => {
            fight_trigger(weapon, on_target, fire_from_tick, tick, configs, config)
        }
        Weapon::ChargeCannon(charge_cannon) => match charge_cannon.charge {
            Charge::Idle => tick.0 >= fire_from_tick,
            Charge::Charging { since_tick } => {
                let cannon = &configs.charge_cannon;
                let damage_at = |tick| cannon.damage(cannon.charge(since_tick, tick));
                damage_at(tick.0) < careful_damage(ship_ends, config)
                    || !on_target && damage_at(tick.0 + 1) < ship_ends.explosive_damage
            }
        },
        Weapon::GrenadeLauncher(_) => false,
    }
}

/// Whether an enemy can't answer for a moment, so it pays to close in: its shield is broken,
/// its gun overheated or being swapped in, or its charge cannon far from full. A grenade
/// launcher reloads faster than a pilot gets there and back.
fn is_vulnerable(
    shield: &Shield,
    weapons: &Weapons,
    tick: SimTick,
    configs: &WeaponConfigs,
) -> bool {
    let harmless = match weapons.active() {
        Weapon::Cannon(cannon) => match cannon.heat {
            Heat::Overheated { .. } => true,
            Heat::Firing(_) => false,
        },
        Weapon::ChargeCannon(cannon) => match cannon.charge {
            Charge::Charging { since_tick } => {
                configs.charge_cannon.charge(since_tick, tick.0) < 0.5
            }
            Charge::Idle => false,
        },
        Weapon::MiningLaser(_) | Weapon::GrenadeLauncher(_) | Weapon::IonCannon(_) => false,
    };
    shield.is_broken() || harmless || !weapons.is_ready()
}

/// How far (m) to stay from an enemy with `enemy_shield` and `enemy_weapons`, fighting with
/// a `weapon` whose shots must land `min_fire_distance` away. It closes in on one that runs
/// from it (`enemy_runs`) or can't answer.
pub(super) fn preferred_distance(
    weapon: WeaponKind,
    min_fire_distance: f32,
    enemy_runs: bool,
    enemy_shield: &Shield,
    enemy_weapons: &Weapons,
    tick: SimTick,
    configs: &WeaponConfigs,
    config: &AiConfig,
) -> f32 {
    let laser = &configs.mining_laser;
    match weapon {
        // Only burns hard up close.
        WeaponKind::MiningLaser => return laser.full_strength_range * 0.75,
        WeaponKind::Cannon
        | WeaponKind::ChargeCannon
        | WeaponKind::GrenadeLauncher
        | WeaponKind::IonCannon => {}
    }
    if enemy_runs || is_vulnerable(enemy_shield, enemy_weapons, tick, configs) {
        return config.press_range.max(min_fire_distance + 2.0);
    }
    let medium = medium_distance(weapon, configs, config);
    match enemy_weapons.fitted() {
        // Where its beam has lost half its strength.
        WeaponKind::MiningLaser => medium.max((laser.full_strength_range + laser.range) / 2.0),
        // Well outside a shell's blast, with time to dodge it.
        WeaponKind::Cannon
        | WeaponKind::ChargeCannon
        | WeaponKind::GrenadeLauncher
        | WeaponKind::IonCannon => medium,
    }
}

/// A medium distance (m), within reach of `weapon`, whatever the enemy.
pub(super) fn medium_distance(
    weapon: WeaponKind,
    configs: &WeaponConfigs,
    config: &AiConfig,
) -> f32 {
    let reach = match weapon {
        // The laser only hits hard up close.
        WeaponKind::MiningLaser => configs.mining_laser.full_strength_range,
        WeaponKind::Cannon
        | WeaponKind::ChargeCannon
        | WeaponKind::GrenadeLauncher
        | WeaponKind::IonCannon => configs.range(weapon) * 0.75,
    };
    (config.engage_range * 0.6).min(reach)
}

/// The way to circle an enemy `offset` away: as `weave` says, the other way if a rock (or
/// anything `is_obstacle`) or the arena's edge is there, or not at all between two.
pub(super) fn strafe_direction(
    weave: Weave,
    here: Vec2,
    offset: Vec2,
    arena: &ArenaConfig,
    spatial: &SpatialQuery,
    is_obstacle: impl Fn(Entity) -> bool,
    config: &AiConfig,
) -> Option<Vec2> {
    // A ship reaches 1.4 m out from its centre.
    let hull = Collider::circle(1.5);
    let is_clear = |way: &Vec2| {
        let Ok(direction) = Dir2::new(*way) else {
            return false;
        };
        // As far as it strafes in a second.
        let look_ahead = config.strafe_speed;
        arena.is_inside(ArenaPart::Whole, here + *way * look_ahead, 0.0)
            && spatial
                .cast_shape_predicate(
                    &hull,
                    here,
                    0.0,
                    direction,
                    &ShapeCastConfig::from_max_distance(look_ahead),
                    &SpatialQueryFilter::default(),
                    &is_obstacle,
                )
                .is_none()
    };
    [weave.direction, weave.direction.reversed()]
        .map(|direction| direction.around(offset))
        .into_iter()
        .find(is_clear)
}

/// The course to stay `distance` (m) from an enemy `offset` away while strafing
/// along `strafe`, keeping pace with it.
pub(super) fn circle(
    offset: Vec2,
    enemy_velocity: Vec2,
    distance: f32,
    strafe: Option<Vec2>,
    config: &AiConfig,
) -> FlightCourse {
    // Full speed until this close (m) to where it wants to be.
    const ARRIVAL: f32 = 6.0;
    let closing = ((offset.length() - distance) / ARRIVAL).clamp(-1.0, 1.0) * config.cruise_speed;
    let wanted = enemy_velocity
        + offset.normalize_or(Vec2::X) * closing
        + strafe.unwrap_or(Vec2::ZERO) * config.strafe_speed;
    FlightCourse {
        velocity: wanted.clamp_length_max(config.fight_speed),
        // It turns round again about as soon, so what lies farther ahead isn't in the way.
        arrives_in: 1.0,
    }
}

/// `thrust` (world space) with the hull's nose turned `towards` the enemy, where the ship is
/// narrowest: it strafes on its side jets, weaker than its engine, but shows no broadside.
pub(super) fn face(towards: Vec2, thrust: Vec2, rotation: Rotation) -> Steering {
    let nose = rotation * Vec2::Y;
    Steering::Relative {
        thrust: rotation.inverse() * thrust,
        // Full turn rate until a quarter of a radian off.
        turn: (nose.angle_to(towards) * 4.0).clamp(-1.0, 1.0),
    }
}

/// The way (unit vector) out of the blast of `projectile`, a shell or rocket at `position`, if it is
/// about to pass or go off near a ship at `here`: across its course, to the side the ship is
/// on. `None` before the pilot has had `reaction_ticks` to notice it. Bolts are too fast.
pub(super) fn dodge(
    projectile: &Projectile,
    position: Vec2,
    projectile_velocity: Vec2,
    here: Vec2,
    velocity: Vec2,
    tick: SimTick,
    reaction_ticks: u32,
    config: &AiConfig,
    rockets: &RocketConfig,
) -> Option<Vec2> {
    let Payload::Burst(burst) = projectile.payload else {
        return None;
    };
    if tick.0 < projectile.fired_tick + reaction_ticks as u64 {
        return None;
    }
    let radius = match burst {
        Burst::Blast(blast) => blast.radius,
        Burst::Emp(pulse) => pulse.radius,
    };
    let relative = projectile_velocity - velocity;
    let course = Dir2::new(relative).ok()?;
    let offset = here - position;
    let ahead = offset.dot(*course);
    // Rockets still speed up.
    let speed = match projectile.kind {
        ProjectileKind::Rocket | ProjectileKind::EmpRocket => {
            relative.length().max(rockets.top_speed * 0.5)
        }
        ProjectileKind::Bolt
        | ProjectileKind::Charged { .. }
        | ProjectileKind::Shell
        | ProjectileKind::Ion => relative.length(),
    };
    if ahead < 0.0 || ahead > speed * config.dodge_secs {
        return None;
    }
    let miss = offset - *course * ahead;
    if miss.length() > radius {
        return None;
    }
    Some(Dir2::new(miss).map_or(course.perp(), |side| *side))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::explosion::Blast;

    /// A shell fired at tick 0 from the origin, flying along +X.
    fn shell() -> Projectile {
        Projectile {
            shooter: Entity::PLACEHOLDER,
            fired_tick: 0,
            expires_tick: 112,
            kind: ProjectileKind::Shell,
            payload: Payload::Burst(Burst::Blast(Blast {
                radius: 4.5,
                damage: 75.0,
                impulse: 4500.0,
            })),
        }
    }

    fn dodge_shot(projectile: &Projectile, here: Vec2, tick: u64) -> Option<Vec2> {
        dodge(
            projectile,
            Vec2::ZERO,
            Vec2::X * 32.0,
            here,
            Vec2::ZERO,
            SimTick(tick),
            20,
            &AiConfig::default(),
            &RocketConfig::default(),
        )
    }

    #[test]
    fn a_pilot_dodges_a_shell_across_its_course_once_it_noticed_it() {
        let here = Vec2::new(20.0, 1.0);
        assert_eq!(dodge_shot(&shell(), here, 19), None, "too soon to notice");
        let way = dodge_shot(&shell(), here, 20).expect("dodges");
        assert!(way.distance(Vec2::Y) < 1e-4, "to the side it is on: {way}");
    }

    #[test]
    fn a_pilot_leaves_shots_that_miss_it_and_bolts() {
        assert_eq!(dodge_shot(&shell(), Vec2::new(20.0, 6.0), 30), None, "wide");
        assert_eq!(dodge_shot(&shell(), Vec2::new(-5.0, 0.0), 30), None, "past");
        assert_eq!(dodge_shot(&shell(), Vec2::new(60.0, 0.0), 30), None, "far");
        let bolt = Projectile {
            kind: ProjectileKind::Bolt,
            payload: Payload::Impact {
                damage: 10.0,
                impulse: 1000.0,
            },
            ..shell()
        };
        assert_eq!(dodge_shot(&bolt, Vec2::new(20.0, 0.0), 30), None, "a bolt");
    }
}
