//! How a pilot flies to its goal: every tick it turns the goal into [`ShipInput`], one
//! function per goal, then steers around rocks and the megastructure and clear of the mines
//! it sees ([`super::steering`]).

use avian2d::prelude::*;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

use super::combat::{
    StationaryFighter, Weave, careful_trigger, circle, dodge, face, fight_trigger, medium_distance,
    preferred_distance, strafe_direction,
};
use super::goals::Arsenal;
use super::goals::operation::machine_spacing;
use super::hiding::HidingPlaces;
use super::loot::{LootSense, Room};
use super::progress::{GivenUp, Outcome, Progress};
use super::sentries::KnownSentry;
use super::steering::{Airspace, Craft, FlightCourse};
use super::{AiConfig, AiGoal, AiPilot, AmbushApproach, Finish, OwnMachine};
use crate::arena::ArenaConfig;
use crate::asteroid::Asteroid;
use crate::beam::{BeamConfig, TractorBeam};
use crate::canister::Canister;
use crate::canister_mount::CanisterMounts;
use crate::clamp::Clamp;
use crate::docking::dock_spot;
use crate::drill::Drill;
use crate::extraction_zone::ExtractionZone;
use crate::grappler::Grappler;
use crate::health::{Health, Shield};
use crate::hold::{Hold, HoldConfig, Thing};
use crate::input::{CarriedCanister, InventoryAction, ShipInput, Steering};
use crate::inventory::InventoryConfig;
use crate::light::Sight;
use crate::machine::{Machine, MachineBodies, MachineBody, MachineKind};
use crate::megastructure::{MegastructureOpenings, MegastructureSegment};
use crate::pickup::Pickup;
use crate::rocket::RocketConfig;
use crate::salvage::{Derelict, HatchContents, HatchPart, SpotState};
use crate::sentry::SentryConfig;
use crate::ship::{Ship, ShipInactive, Turret};
use crate::ship_end::ShipEndConfig;
use crate::ship_stats::{ModuleConfig, ShipOutput, ShipStats};
use crate::slice::CrossSection;
use crate::transport::{Transport, TransportConfig, TransportState};
use crate::weapon::{Projectile, WeaponConfigs, WeaponKind, Weapons};
use crate::{SimTick, TICK_HZ};

/// What flying knows of the world, besides the pilots' own ships.
#[derive(SystemParam)]
pub(super) struct FlightWorld<'w, 's> {
    tick: Res<'w, SimTick>,
    config: Res<'w, AiConfig>,
    weapon_configs: WeaponConfigs<'w>,
    transport_config: Res<'w, TransportConfig>,
    rocket_config: Res<'w, RocketConfig>,
    sentry_config: Res<'w, SentryConfig>,
    ship_end_config: Res<'w, ShipEndConfig>,
    beam_config: Res<'w, BeamConfig>,
    hold_config: Res<'w, HoldConfig>,
    inventory_config: Res<'w, InventoryConfig>,
    modules: Res<'w, ModuleConfig>,
    arena: Res<'w, ArenaConfig>,
    openings: Res<'w, MegastructureOpenings>,
    airspace: Airspace<'w, 's>,
    hiding: HidingPlaces<'w, 's>,
    spatial: SpatialQuery<'w, 's>,
    machine_bodies: MachineBodies<'w>,
    obstacles: Query<'w, 's, (), Or<(With<Asteroid>, With<MegastructureSegment>)>>,
    bodies: Query<'w, 's, (&'static Position, Option<&'static LinearVelocity>)>,
    ships: Query<'w, 's, (&'static Shield, &'static Weapons), With<Ship>>,
    healths: Query<'w, 's, &'static Health>,
    shields: Query<'w, 's, &'static Shield>,
    projectiles: Query<
        'w,
        's,
        (
            &'static Projectile,
            &'static Position,
            &'static LinearVelocity,
        ),
    >,
    transports: Query<'w, 's, (&'static Transport, &'static Position, &'static Rotation)>,
    asteroids: Query<
        'w,
        's,
        (&'static Position, &'static Rotation, &'static CrossSection),
        With<Asteroid>,
    >,
    derelicts: Query<
        'w,
        's,
        (
            &'static Derelict,
            &'static HatchContents,
            &'static Position,
            &'static Rotation,
            &'static LinearVelocity,
        ),
    >,
    pickups: Query<'w, 's, &'static Pickup>,
    canisters: Query<'w, 's, &'static Canister>,
    zones: Query<'w, 's, &'static ExtractionZone>,
    grapplers: Query<'w, 's, &'static Grappler>,
    rocks: Query<'w, 's, &'static Position, With<Asteroid>>,
    machines: Query<
        'w,
        's,
        (
            Entity,
            &'static Machine,
            &'static Position,
            &'static Rotation,
        ),
    >,
}

impl FlightWorld<'_, '_> {
    fn has_broken_shield(&self, ship: Entity) -> bool {
        self.ships
            .get(ship)
            .is_ok_and(|(shield, _)| shield.is_broken())
    }

    /// Where the target of an errand is.
    fn destination(&self, target: Entity) -> Option<Vec2> {
        self.zones
            .get(target)
            .map(ExtractionZone::centre)
            .or_else(|_| self.bodies.get(target).map(|(position, _)| position.0))
            .ok()
    }

    /// Where a pilot at `here` flies to for `goal`, if it may take a detour through the dark
    /// on the way.
    fn quiet_destination(&self, here: Vec2, goal: AiGoal) -> Option<Vec2> {
        match goal {
            AiGoal::CallTransport { zone } => {
                let inner = self
                    .zones
                    .get(zone)
                    .ok()?
                    .area()
                    .inflate(-self.config.zone_inset * 2.0);
                Some(here.clamp(inner.min, inner.max))
            }
            AiGoal::SetMachine { .. }
            | AiGoal::TendRig { .. }
            | AiGoal::PackMachine { .. }
            | AiGoal::StealMachine { .. }
            | AiGoal::TakeCanister { .. }
            | AiGoal::Collect { .. }
            | AiGoal::Salvage { .. }
            | AiGoal::Mine { .. } => goal.errand().and_then(|target| self.destination(target)),
            AiGoal::Wander { point } => Some(point),
            AiGoal::Guard { post } => Some(post),
            // In a hurry, close by, or not to be hidden anyway.
            AiGoal::Idle
            | AiGoal::ShootSeeker { .. }
            | AiGoal::ShootScout { .. }
            | AiGoal::ShootDrone { .. }
            | AiGoal::Flee { .. }
            | AiGoal::Engage { .. }
            | AiGoal::TakeCover { .. }
            | AiGoal::Ambush { .. }
            | AiGoal::Search { .. }
            | AiGoal::Evacuate { .. }
            | AiGoal::Stash { .. }
            | AiGoal::Raid { .. }
            | AiGoal::Bank { .. } => None,
        }
    }

    /// Whether a pilot with `goal` keeps its thrust below what gives it away, with an enemy
    /// about that may not have noticed it.
    fn flies_quietly(&self, goal: AiGoal, sight: &Sight) -> bool {
        match goal {
            // Once out of its sight.
            AiGoal::Flee { threat, .. } => !sight.visible.contains(&threat),
            AiGoal::ShootSeeker { .. }
            | AiGoal::ShootScout { .. }
            | AiGoal::ShootDrone { .. }
            | AiGoal::Engage { .. }
            | AiGoal::TakeCover { .. }
            | AiGoal::Raid { .. } => false,
            AiGoal::Idle
            | AiGoal::Ambush { .. }
            | AiGoal::Search { .. }
            | AiGoal::CallTransport { .. }
            | AiGoal::Evacuate { .. }
            | AiGoal::Stash { .. }
            | AiGoal::SetMachine { .. }
            | AiGoal::TendRig { .. }
            | AiGoal::PackMachine { .. }
            | AiGoal::StealMachine { .. }
            | AiGoal::TakeCanister { .. }
            | AiGoal::Guard { .. }
            | AiGoal::Bank { .. }
            | AiGoal::Collect { .. }
            | AiGoal::Salvage { .. }
            | AiGoal::Mine { .. }
            | AiGoal::Wander { .. } => true,
        }
    }
}

/// A pilot at the controls this tick: its ship and what its weapon can do.
struct Cockpit<'a> {
    /// Its misjudgement of the intercept point (rad).
    aim_error: f32,
    /// Which way it circles its enemy.
    weave: Weave,
    /// Fights like a [`StationaryFighter`].
    stationary: bool,
    here: Vec2,
    velocity: Vec2,
    /// How far (m) its hull reaches from `here`.
    hull_reach: f32,
    /// Where the turret points.
    barrel: Vec2,
    sight: &'a Sight,
    /// The place in the dark it goes by on its way.
    via: Option<Vec2>,
    weapons: &'a Weapons,
    hold: &'a Hold,
    mounts: &'a CanisterMounts,
    beam: &'a TractorBeam,
    clamp: &'a Clamp,
    /// Whether it held these buttons last tick: clamping, docking and letting go act on a fresh
    /// press.
    attach_held: bool,
    let_go_held: bool,
    /// The machines it set up.
    machines: &'a [OwnMachine],
    sense: LootSense<'a>,
    /// The active weapon.
    weapon: WeaponKind,
    range: f32,
    /// Where a shot may land, at the least, so its blast spares us.
    min_fire_distance: f32,
}

impl Cockpit<'_> {
    fn in_range(&self, distance: f32) -> bool {
        distance > self.min_fire_distance && distance < self.range
    }

    /// Where to aim to hit a body at `target` moving at `target_velocity`, relative to the
    /// ship: each shot is led by its own flight time (the slow shell most, the beam not at
    /// all).
    fn intercept(&self, world: &FlightWorld, target: Vec2, target_velocity: Vec2) -> Vec2 {
        let offset = target - self.here;
        let relative_velocity = target_velocity - self.velocity;
        offset
            + relative_velocity
                * world
                    .weapon_configs
                    .flight_time(self.weapon, offset.length())
    }

    fn on_target(&self, aim: Vec2, tolerance: f32) -> bool {
        self.barrel.angle_to(aim).abs() < tolerance
    }

    /// Whether to hold the trigger to shoot down `target`, small and unshielded, aiming at
    /// `aim`.
    fn shoots_down(&self, world: &FlightWorld, target: Entity, aim: Vec2) -> bool {
        let health = world.healths.get(target).map_or(0.0, |h| h.current);
        let on_target =
            self.on_target(aim, world.config.fire_tolerance) && self.in_range(aim.length());
        world.weapon_configs.destroying_trigger(
            self.weapons.active(),
            health,
            on_target,
            world.tick.0,
        )
    }

    /// Seek `target`, by way of an opening if the megastructure is in the way, and of the dark
    /// place it picked. `velocity` is the ship's, relative to whatever it keeps pace with.
    fn steer(
        &self,
        world: &FlightWorld,
        velocity: Vec2,
        target: Vec2,
        speed: f32,
        arrival_radius: f32,
    ) -> FlightCourse {
        let config = &world.config;
        let waypoint = self.via.or_else(|| {
            world.openings.waypoint(
                self.here,
                target,
                config.megastructure_clearance,
                &world.arena,
            )
        });
        let course = match waypoint {
            Some(waypoint) => FlightCourse::towards(self.here, waypoint, speed, 0.0),
            None => FlightCourse::towards(self.here, target, speed, arrival_radius),
        };
        course.moving_with(self.velocity - velocity)
    }

    /// How the pilot gets what it wants into the hold: take it, or first throw out what
    /// makes room. A press acts once, so it lets go every other tick to press again.
    fn press_for(
        &self,
        world: &FlightWorld,
        room: Room,
        take: InventoryAction,
    ) -> Option<InventoryAction> {
        let press = match room {
            Room::Fits => Some(take),
            Room::Drop(action) => Some(action),
            Room::None => None,
        };
        press.filter(|_| world.tick.0.is_multiple_of(2))
    }
}

pub(super) fn fly_to_goals(
    world: FlightWorld,
    mut pilots: Query<
        (
            &mut AiPilot,
            &mut ShipInput,
            (&Position, &Rotation),
            &Turret,
            &LinearVelocity,
            &Sight,
            &Weapons,
            (&Hold, &CanisterMounts),
            &TractorBeam,
            &Clamp,
            (&ShipStats, &ShipOutput, &Mass),
            Has<StationaryFighter>,
        ),
        Without<ShipInactive>,
    >,
) {
    let config = &world.config;
    for (
        mut pilot,
        mut input,
        (position, rotation),
        turret,
        velocity,
        sight,
        weapons,
        (hold, mounts),
        beam,
        clamp,
        (stats, output, mass),
        stationary,
    ) in &mut pilots
    {
        let weapon = weapons.active().kind();
        let here = position.0;
        plan_quiet_way(&mut pilot, here, hold, &world);
        let cockpit = Cockpit {
            aim_error: pilot.aim_error,
            weave: pilot.weave,
            stationary,
            here,
            hull_reach: stats.hull_reach(),
            velocity: velocity.0,
            barrel: turret.direction(),
            sight,
            via: pilot.quiet_way.and_then(|way| way.via),
            weapons,
            hold,
            mounts,
            beam,
            clamp,
            attach_held: input.attach,
            let_go_held: input.let_go,
            machines: &pilot.machines,
            sense: LootSense {
                hold,
                weapons,
                hold_config: &world.hold_config,
                inventory_config: &world.inventory_config,
                gear_worth: config.gear_worth,
            },
            weapon,
            range: world.weapon_configs.range(weapon),
            min_fire_distance: match weapon {
                WeaponKind::GrenadeLauncher => {
                    world.weapon_configs.grenade_launcher.blast.radius + config.blast_margin
                }
                WeaponKind::MiningLaser
                | WeaponKind::Cannon
                | WeaponKind::ChargeCannon
                | WeaponKind::IonCannon => 0.0,
            },
        };
        let mut next = ShipInput {
            // Fight with the best weapon aboard: equip it once (a press acts once).
            inventory: match pilot.goal {
                AiGoal::ShootDrone { .. } => Some(drone_weapon(weapons, hold)),
                AiGoal::Engage {
                    enemy,
                    finish: Finish::Careful { weapon },
                    ..
                } if world.has_broken_shield(enemy) => Some(weapon),
                goal => goal.opponent().map(|opponent| {
                    let configs = &world.weapon_configs;
                    // Seekers and scouts have none.
                    let shield = world
                        .shields
                        .get(opponent)
                        .map_or(0.0, |shield| shield.charge);
                    let equip_secs = world.inventory_config.equip_ticks as f32 / TICK_HZ as f32;
                    Arsenal::of(weapons, hold, configs).choose(shield, weapon, equip_secs, configs)
                }),
            }
            .filter(|&wanted| wanted != weapons.fitted())
            .map(InventoryAction::Equip),
            ..default()
        };
        let goal = pilot.goal;
        let mut course = match goal {
            AiGoal::Idle => FlightCourse::STOP,
            AiGoal::ShootSeeker { seeker } => shoot_seeker(&cockpit, &world, &mut next, seeker),
            AiGoal::ShootScout {
                scout,
                fire_from_tick,
            } => shoot_scout(&cockpit, &world, &mut next, scout, fire_from_tick),
            AiGoal::ShootDrone {
                drone,
                fire_from_tick,
            } => shoot_drone(&cockpit, &world, &mut next, drone, fire_from_tick),
            AiGoal::Flee {
                threat, hide_at, ..
            } => flee(&cockpit, &world, &mut next, threat, hide_at),
            AiGoal::Engage {
                enemy,
                fire_from_tick,
                finish,
            } => engage(&cockpit, &world, &mut next, enemy, fire_from_tick, finish),
            AiGoal::TakeCover {
                enemy,
                fire_from_tick,
                hide_at,
                ..
            } => take_cover(&cockpit, &world, &mut next, enemy, fire_from_tick, hide_at),
            AiGoal::Ambush { prey, approach, .. } => {
                ambush(&cockpit, &world, &mut next, prey, approach)
            }
            AiGoal::Search { point, .. } => search(&cockpit, &world, &mut next, point),
            AiGoal::CallTransport { zone } => call_transport(&cockpit, &world, &mut next, zone),
            AiGoal::Evacuate { transport } => evacuate(&cockpit, &world, &mut next, transport),
            AiGoal::Stash { canister } => stash(&cockpit, &world, &mut next, canister),
            AiGoal::SetMachine {
                kind,
                rock,
                surface,
            } => set_machine(&cockpit, &world, &mut next, kind, rock, surface),
            AiGoal::TendRig { rig, canister } => {
                tend_rig(&cockpit, &world, &mut next, rig, canister)
            }
            AiGoal::PackMachine { machine } | AiGoal::StealMachine { machine } => {
                pack_machine(&cockpit, &world, &mut next, machine)
            }
            AiGoal::TakeCanister { canister } => {
                take_canister(&cockpit, &world, &mut next, canister)
            }
            AiGoal::Guard { post } => guard(&cockpit, &world, &mut next, post),
            AiGoal::Raid { transport } => raid(&cockpit, &world, &mut next, transport),
            AiGoal::Bank {
                canister,
                transport,
            } => bank(&cockpit, &world, &mut next, canister, transport),
            AiGoal::Collect { pickup } => collect(&cockpit, &world, &mut next, pickup),
            AiGoal::Salvage { body } => salvage(&cockpit, &world, &mut next, body),
            AiGoal::Mine { asteroid } => {
                mine(&cockpit, &world, &mut next, asteroid, &pilot.sentries)
            }
            AiGoal::Wander { point } => wander(&cockpit, &world, &mut next, point),
        };

        let mining =
            if let AiGoal::Mine { asteroid } | AiGoal::SetMachine { rock: asteroid, .. } = goal {
                Some(asteroid)
            } else {
                None
            };
        // A fresh press lets go of a rock the pilot no longer mines, or is done drilling.
        let lets_go = match *clamp {
            Clamp::Approaching { .. }
            | Clamp::Gripping { .. }
            | Clamp::Clamped {
                drill: Drill::Drilling { .. },
                ..
            } => clamp.rock() != mining,
            Clamp::Clamped {
                drill: Drill::Idle | Drill::Retracting { .. },
                ..
            } => true,
            Clamp::Open | Clamp::Releasing { .. } => false,
        };
        if lets_go {
            next.let_go = !input.let_go;
        }

        // Weaving in a fight, it may well stay around one spot. To mine, only being clamped on
        // is work: the beam may catch the rock where a sentry covers it again and again.
        let at_work = clamp.is_welded()
            || next.beacon
            || matches!(goal, AiGoal::Engage { .. })
            || mining.is_none()
                && goal
                    .errand()
                    .is_some_and(|target| beam.target() == Some(target))
            || matches!(goal, AiGoal::TendRig { canister: Some(canister), .. }
                if beam.target() == Some(canister));
        if at_work {
            pilot.progress = Progress::new(here, world.tick.0);
        } else {
            let remaining = goal
                .errand()
                .and_then(|target| world.destination(target))
                .map(|destination| destination.distance(here));
            match pilot.progress.update(
                config,
                world.tick.0,
                here,
                remaining,
                course.velocity.length(),
            ) {
                Outcome::FlyOn { turn } => {
                    course.velocity = Rot2::radians(turn) * course.velocity;
                }
                Outcome::GiveUp => {
                    pilot.progress = Progress::new(here, world.tick.0);
                    match goal.errand() {
                        // Think again right away, about something else.
                        Some(target) => {
                            pilot.given_up.push(GivenUp {
                                target,
                                until_tick: world.tick.0 + config.given_up_ticks as u64,
                            });
                            pilot.next_think_tick = 0;
                        }
                        None => {
                            // Wander somewhere else.
                            if let AiGoal::Wander { .. } = goal {
                                pilot.goal = AiGoal::Idle;
                                pilot.next_think_tick = 0;
                            }
                        }
                    }
                }
            }
        }

        // Get out of the blast of a shell or rocket coming at it, whatever its goal. It sees a
        // shot while it sees who fired it, like a player.
        let incoming = world
            .projectiles
            .iter()
            .filter(|(projectile, ..)| !stationary && sight.visible.contains(&projectile.shooter))
            .find_map(|(projectile, shot_position, shot_velocity)| {
                dodge(
                    projectile,
                    shot_position.0,
                    shot_velocity.0,
                    here,
                    velocity.0,
                    *world.tick,
                    pilot.dodge_reaction_ticks,
                    config,
                    &world.rocket_config,
                )
            });
        if let Some(way) = incoming {
            course = FlightCourse {
                velocity: velocity.0 + way * config.cruise_speed,
                arrives_in: f32::INFINITY,
            };
        }
        // Circling an enemy, it keeps its nose on it, also round a rock.
        let facing = if let AiGoal::Engage { enemy, .. } = goal
            && !stationary
            && incoming.is_none()
        {
            let enemy = world.bodies.get(enemy).ok();
            enemy.map(|(enemy_position, _)| enemy_position.0 - here)
        } else {
            None
        };

        // The approach flies the ship itself, and clamped on its engines would only push the
        // rock and give it away: it keeps them quiet.
        let flies_free = *clamp == Clamp::Open;
        next.brake &= flies_free;
        next.steering = if !flies_free || next.brake && course == FlightCourse::STOP {
            Steering::Absolute { thrust: Vec2::ZERO }
        } else {
            let enemy_about = pilot
                .suspicions
                .iter()
                .any(|suspicion| suspicion.position.distance(here) <= config.suspicion_range);
            let thrust_limit =
                if enemy_about && incoming.is_none() && world.flies_quietly(goal, sight) {
                    config.quiet_thrust
                } else {
                    1.0
                };
            let craft = Craft {
                here,
                velocity: velocity.0,
                acceleration: thrust_limit * output.forward.force / mass.0.max(1e-3),
                radius: stats.hull_reach(),
                sight,
                sentries: &pilot.sentries,
            };
            let thrust = world
                .airspace
                .steer(&craft, course)
                .clamp_length_max(thrust_limit);
            match facing {
                Some(enemy_offset) => face(enemy_offset, thrust, *rotation),
                None => Steering::Absolute { thrust },
            }
        };
        input.set_if_neq(next);
    }
}

/// Picks the way through the dark to where the pilot is going, afresh every now and then.
fn plan_quiet_way(pilot: &mut AiPilot, here: Vec2, hold: &Hold, world: &FlightWorld) {
    /// Nearer than this (m), a detour isn't worth it.
    const NEAR: f32 = 25.0;
    let config = &world.config;
    let destination = world
        .quiet_destination(here, pilot.goal)
        .map(|destination| {
            world
                .openings
                .waypoint(
                    here,
                    destination,
                    config.megastructure_clearance,
                    &world.arena,
                )
                .unwrap_or(destination)
        })
        .filter(|destination| destination.distance(here) > NEAR);
    let Some(destination) = destination else {
        pilot.quiet_way = None;
        return;
    };
    if pilot
        .quiet_way
        .is_some_and(|way| way.holds(here, destination, *world.tick))
    {
        return;
    }
    let cargo = hold.crystal_share(&world.hold_config);
    let light_cost = (config.light_cost + config.light_cost_full_hold * cargo)
        * config.leanings(pilot.temperament).light_cost;
    let way = world.hiding.quiet_way(
        here,
        destination,
        &pilot.suspicions,
        light_cost,
        pilot.quiet_way,
    );
    pilot.quiet_way = Some(way);
}

/// Dark and quiet, the turret on the prey, so the first shot goes where it should.
fn ambush(
    cockpit: &Cockpit,
    world: &FlightWorld,
    next: &mut ShipInput,
    prey: Entity,
    approach: AmbushApproach,
) -> FlightCourse {
    let Ok((target, target_velocity)) = world.bodies.get(prey) else {
        return FlightCourse::STOP;
    };
    next.aim = cockpit.intercept(world, target.0, target_velocity.map_or(Vec2::ZERO, |v| v.0));
    match approach {
        AmbushApproach::CloseIn => cockpit.steer(
            world,
            cockpit.velocity,
            target.0,
            world.config.cruise_speed * 0.6,
            0.0,
        ),
        AmbushApproach::LieInWait => FlightCourse::STOP,
    }
}

/// Perfect aim and no reaction time: a seeker is small and closes fast. Backing away buys
/// time to shoot it before it gets close.
fn shoot_seeker(
    cockpit: &Cockpit,
    world: &FlightWorld,
    next: &mut ShipInput,
    seeker: Entity,
) -> FlightCourse {
    let config = &world.config;
    let Ok((target, target_velocity)) = world.bodies.get(seeker) else {
        return FlightCourse::STOP;
    };
    next.aim = cockpit.intercept(world, target.0, target_velocity.map_or(Vec2::ZERO, |v| v.0));
    next.fire = cockpit.shoots_down(world, seeker, next.aim);
    let offset = target.0 - cockpit.here;
    let away = cockpit.here - offset.normalize_or(Vec2::X) * config.engage_range;
    cockpit.steer(world, cockpit.velocity, away, config.cruise_speed, 0.0)
}

/// Perfect aim, like at a seeker, after the reaction time: a pilot gets about half a second
/// to kill it before its signal is done. Close in while it is out of range.
fn shoot_scout(
    cockpit: &Cockpit,
    world: &FlightWorld,
    next: &mut ShipInput,
    scout: Entity,
    fire_from_tick: u64,
) -> FlightCourse {
    let config = &world.config;
    let Ok((target, target_velocity)) = world.bodies.get(scout) else {
        return FlightCourse::STOP;
    };
    next.aim = cockpit.intercept(world, target.0, target_velocity.map_or(Vec2::ZERO, |v| v.0));
    next.fire = world.tick.0 >= fire_from_tick && cockpit.shoots_down(world, scout, next.aim);
    let offset = target.0 - cockpit.here;
    if cockpit.in_range(offset.length() * 1.5) {
        FlightCourse::STOP
    } else {
        cockpit.steer(world, cockpit.velocity, target.0, config.cruise_speed, 0.0)
    }
}

/// The weapon for a small thing close by: the fitted one, unless that is a grenade launcher,
/// whose own blast would hit the ship, or an ion cannon, which would hardly hurt it, and there
/// is another aboard.
fn drone_weapon(weapons: &Weapons, hold: &Hold) -> WeaponKind {
    std::iter::once(weapons.fitted())
        .chain(hold.weapons().iter().copied())
        .find(|kind| match kind {
            WeaponKind::MiningLaser | WeaponKind::Cannon | WeaponKind::ChargeCannon => true,
            WeaponKind::GrenadeLauncher | WeaponKind::IonCannon => false,
        })
        .unwrap_or(weapons.fitted())
}

/// Perfect aim after the reaction time, like at a scout. Backs away from a grappler, and once
/// it holds the ship, pulls away from the rock it drags it to; closes in on a scavenger.
fn shoot_drone(
    cockpit: &Cockpit,
    world: &FlightWorld,
    next: &mut ShipInput,
    drone: Entity,
    fire_from_tick: u64,
) -> FlightCourse {
    let config = &world.config;
    let here = cockpit.here;
    let Ok((target, target_velocity)) = world.bodies.get(drone) else {
        return FlightCourse::STOP;
    };
    next.aim = cockpit.intercept(world, target.0, target_velocity.map_or(Vec2::ZERO, |v| v.0));
    let on_target =
        cockpit.on_target(next.aim, config.fire_tolerance) && cockpit.in_range(next.aim.length());
    next.fire = world.tick.0 >= fire_from_tick
        && world.weapon_configs.sustained_trigger(
            cockpit.weapons.active(),
            on_target,
            world.tick.0,
        );
    let away_from = |point: Vec2| {
        let away = here + (here - point).normalize_or(Vec2::X) * config.engage_range;
        cockpit.steer(world, cockpit.velocity, away, config.cruise_speed, 0.0)
    };
    match world.grapplers.get(drone) {
        Ok(Grappler::Reeling { .. }) => {
            let rock = world.rocks.iter().map(|rock| rock.0).min_by(|a, b| {
                a.distance_squared(here)
                    .total_cmp(&b.distance_squared(here))
            });
            away_from(rock.unwrap_or(target.0))
        }
        Ok(
            Grappler::Drifting
            | Grappler::Approaching { .. }
            | Grappler::Searching { .. }
            | Grappler::Retreating { .. },
        ) => away_from(target.0),
        Err(_) if cockpit.in_range(target.0.distance(here) * 1.5) => FlightCourse::STOP,
        Err(_) => cockpit.steer(world, cockpit.velocity, target.0, config.cruise_speed, 0.0),
    }
}

/// Lights off, full speed to cover; fire back only at a threat that is close and in sight,
/// so as not to show where we are.
fn flee(
    cockpit: &Cockpit,
    world: &FlightWorld,
    next: &mut ShipInput,
    threat: Entity,
    hide_at: Vec2,
) -> FlightCourse {
    let config = &world.config;
    let course = cockpit.steer(world, cockpit.velocity, hide_at, config.cruise_speed, 3.0);
    next.aim = course.velocity;
    let close_threat = cockpit
        .sight
        .visible
        .contains(&threat)
        .then(|| world.bodies.get(threat).ok())
        .flatten()
        .filter(|(target, _)| target.0.distance(cockpit.here) < config.cornered_range);
    if let Some((target, target_velocity)) = close_threat {
        let intercept =
            cockpit.intercept(world, target.0, target_velocity.map_or(Vec2::ZERO, |v| v.0));
        next.aim = Rot2::radians(cockpit.aim_error) * intercept;
        let on_target = cockpit.on_target(next.aim, config.fire_tolerance)
            && cockpit.in_range(intercept.length());
        next.fire = world.weapon_configs.sustained_trigger(
            cockpit.weapons.active(),
            on_target,
            world.tick.0,
        );
    }
    course
}

/// Circle and weave at the distance the matchup asks for, keeping pace with the enemy, and
/// shoot.
fn engage(
    cockpit: &Cockpit,
    world: &FlightWorld,
    next: &mut ShipInput,
    enemy: Entity,
    fire_from_tick: u64,
    finish: Finish,
) -> FlightCourse {
    let config = &world.config;
    let (Ok((target, target_velocity)), Ok((shield, weapons))) =
        (world.bodies.get(enemy), world.ships.get(enemy))
    else {
        return FlightCourse::STOP;
    };
    let target_velocity = target_velocity.map_or(Vec2::ZERO, |v| v.0);
    // A hit that breaks the shield does the ship no harm, so until then anything goes.
    let finish = if shield.is_broken() {
        finish
    } else {
        Finish::Sure
    };
    shoot(
        cockpit,
        world,
        next,
        target.0,
        target_velocity,
        fire_from_tick,
        finish,
    );
    let offset = target.0 - cockpit.here;
    if cockpit.stationary {
        let distance = medium_distance(cockpit.weapon, &world.weapon_configs, config);
        let station = target.0 - offset.normalize_or(Vec2::X) * distance;
        return cockpit.steer(world, cockpit.velocity, station, config.cruise_speed, 6.0);
    }
    if let Some(opening) = world.openings.waypoint(
        cockpit.here,
        target.0,
        config.megastructure_clearance,
        &world.arena,
    ) {
        return FlightCourse::towards(cockpit.here, opening, config.cruise_speed, 0.0);
    }
    let distance = preferred_distance(
        cockpit.weapon,
        cockpit.min_fire_distance,
        target_velocity.dot(offset.normalize_or(Vec2::X)) > config.cruise_speed * 0.5,
        shield,
        weapons,
        *world.tick,
        &world.weapon_configs,
        config,
    );
    let strafe = strafe_direction(
        cockpit.weave,
        cockpit.here,
        offset,
        &world.arena,
        &world.spatial,
        |e| world.obstacles.contains(e),
        config,
    );
    circle(offset, target_velocity, distance, strafe, config)
}

/// Full speed behind the rock, shooting at the enemy while it is in sight.
fn take_cover(
    cockpit: &Cockpit,
    world: &FlightWorld,
    next: &mut ShipInput,
    enemy: Entity,
    fire_from_tick: u64,
    hide_at: Vec2,
) -> FlightCourse {
    let config = &world.config;
    let course = cockpit.steer(world, cockpit.velocity, hide_at, config.cruise_speed, 3.0);
    next.aim = course.velocity;
    if cockpit.sight.visible.contains(&enemy)
        && let Ok((target, target_velocity)) = world.bodies.get(enemy)
    {
        let target_velocity = target_velocity.map_or(Vec2::ZERO, |v| v.0);
        shoot(
            cockpit,
            world,
            next,
            target.0,
            target_velocity,
            fire_from_tick,
            Finish::Sure,
        );
    }
    course
}

/// Lead an enemy at `target`, misjudging it, and fire after the reaction time as
/// [`fight_trigger`] or, for a careful `finish`, [`careful_trigger`] says.
fn shoot(
    cockpit: &Cockpit,
    world: &FlightWorld,
    next: &mut ShipInput,
    target: Vec2,
    target_velocity: Vec2,
    fire_from_tick: u64,
    finish: Finish,
) {
    let config = &world.config;
    let intercept = cockpit.intercept(world, target, target_velocity);
    next.aim = Rot2::radians(cockpit.aim_error) * intercept;
    let on_target =
        cockpit.on_target(next.aim, config.fire_tolerance) && cockpit.in_range(intercept.length());
    let weapon = cockpit.weapons.active();
    next.fire = match finish {
        Finish::Sure => fight_trigger(
            weapon,
            on_target,
            fire_from_tick,
            *world.tick,
            &world.weapon_configs,
            config,
        ),
        Finish::Careful { .. } => careful_trigger(
            weapon,
            on_target,
            fire_from_tick,
            *world.tick,
            &world.weapon_configs,
            config,
            &world.ship_end_config,
        ),
    };
}

/// Slowly, lights on, sweeping the headlight across the course on the way and all around
/// once there.
fn search(
    cockpit: &Cockpit,
    world: &FlightWorld,
    next: &mut ShipInput,
    point: Vec2,
) -> FlightCourse {
    let config = &world.config;
    let course = cockpit.steer(world, cockpit.velocity, point, config.search_speed, 6.0);
    let offset = point - cockpit.here;
    let sweep = world.tick.0 as f32 / TICK_HZ as f32 * config.search_sweep_rate;
    next.aim = if offset.length() > 6.0 {
        Rot2::radians(config.search_sweep_angle * sweep.sin()) * offset
    } else {
        Vec2::from_angle(sweep)
    };
    next.lights = true;
    course
}

/// Into the zone the shortest way, then stop and call.
fn call_transport(
    cockpit: &Cockpit,
    world: &FlightWorld,
    next: &mut ShipInput,
    zone: Entity,
) -> FlightCourse {
    let config = &world.config;
    let Ok(zone) = world.zones.get(zone) else {
        return FlightCourse::STOP;
    };
    let area = zone.area();
    if area.inflate(-config.zone_inset).contains(cockpit.here) {
        next.beacon = true;
        next.brake = true;
        return FlightCourse::STOP;
    }
    let inner = area.inflate(-config.zone_inset * 2.0);
    let inside = cockpit.here.clamp(inner.min, inner.max);
    let course = cockpit.steer(world, cockpit.velocity, inside, config.cruise_speed, 4.0);
    next.aim = course.velocity;
    course
}

/// Meet our transport: wait beside its lane at the beacon, then dock with it by its stern, or
/// hold the beam on it while the hold empties.
fn evacuate(
    cockpit: &Cockpit,
    world: &FlightWorld,
    next: &mut ShipInput,
    entity: Entity,
) -> FlightCourse {
    let (config, transport_config) = (&world.config, &world.transport_config);
    let here = cockpit.here;
    let Ok((transport, transport_position, transport_rotation)) = world.transports.get(entity)
    else {
        return FlightCourse::STOP;
    };
    let to_world = |local: Vec2| transport_position.0 + *transport_rotation * local;
    // The warp hurts ships in the lane, so wait beside it at the beacon.
    let meeting_point = match transport.state {
        TransportState::WarpingIn { lane, .. } => {
            let approach = lane.direction();
            let side = if approach.perp_dot(here - transport.beacon) >= 0.0 {
                1.0
            } else {
                -1.0
            };
            // Whichever way the ship points; a ship without a shield doesn't survive the warp.
            const MARGIN: f32 = 0.5;
            let clearance = transport_config.lane_width * 0.5 + cockpit.hull_reach + MARGIN;
            transport.beacon + approach.perp() * side * clearance
        }
        // Hold off the hull and keep the beam on it while the hold empties, and follow it a
        // little way as it leaves.
        TransportState::Loading { .. } | TransportState::Hauling { .. } => {
            let away = (here - transport_position.0).normalize_or(Vec2::X);
            transport_position.0 + away * config.tether_standoff
        }
        // Behind the stern, round the hull rather than into it.
        TransportState::Waiting { .. } => {
            let half = transport_config.half_size;
            let local = transport_rotation.inverse() * (here - transport_position.0);
            let clear_of_flank = half.x + cockpit.hull_reach + 1.0;
            to_world(if local.y < -half.y {
                Vec2::NEG_Y * (half.y + cockpit.hull_reach + config.dock_standoff)
            } else if local.x.abs() < clear_of_flank - 1.0 && local.y > half.y {
                Vec2::new(clear_of_flank.copysign(local.x), half.y)
            } else {
                Vec2::new(clear_of_flank.copysign(local.x), -half.y - 2.0)
            })
        }
        // The winch does the rest.
        TransportState::Docking { .. } => return FlightCourse::STOP,
        TransportState::Aborted { .. }
        | TransportState::Berthing { .. }
        | TransportState::Departing { .. }
        | TransportState::LeavingEmpty { .. } => transport.beacon,
    };
    let course = cockpit.steer(
        world,
        cockpit.velocity,
        meeting_point,
        config.cruise_speed,
        6.0,
    );
    next.aim = course.velocity;
    if transport.state.takes_cargo(world.tick.0) {
        next.aim = transport_position.0 - here;
        // Let go of a snapped beam, or one that caught something else on the way, to fire
        // again.
        next.beam = match *cockpit.beam {
            TractorBeam::Attached { target, .. } => target == entity,
            TractorBeam::Broken => false,
            TractorBeam::Idle | TractorBeam::Searching { .. } => {
                cockpit.on_target(next.aim, config.fire_tolerance)
                    && here.distance(meeting_point) < config.tether_standoff
            }
        };
    } else if let TransportState::Waiting { .. } = transport.state {
        let stern = to_world(transport_config.winch());
        next.aim = stern - here;
        let behind = transport_rotation.inverse() * (here - stern);
        let spot = dock_spot(transport_config, transport.caller, cockpit.beam, |target| {
            world.transports.get(target).ok().map(|(found, ..)| found)
        });
        next.beam = match *cockpit.beam {
            TractorBeam::Attached { .. } => spot.is_ok(),
            TractorBeam::Broken => false,
            TractorBeam::Idle | TractorBeam::Searching { .. } => {
                behind.y < 0.0
                    && here.distance(stern) < config.tether_standoff + cockpit.hull_reach
                    && cockpit.on_target(next.aim, config.fire_tolerance)
            }
        };
        next.attach = spot.is_ok() && !cockpit.attach_held;
    }
    course
}

/// Fill a canister from the hold, the most valuable kind first.
fn stash(
    cockpit: &Cockpit,
    world: &FlightWorld,
    next: &mut ShipInput,
    canister: CarriedCanister,
) -> FlightCourse {
    let config = &world.config;
    let best_kind = cockpit.hold.crystals().best_kind();
    match canister {
        CarriedCanister::Mounted(mount) => {
            // Fill it where it hangs, holding still.
            next.brake = true;
            next.inventory = best_kind.map(|kind| InventoryAction::FillCanister {
                canister: CarriedCanister::Mounted(mount),
                kind,
            });
            FlightCourse::STOP
        }
        CarriedCanister::Towed(canister) => {
            let Ok((target, _)) = world.bodies.get(canister) else {
                return FlightCourse::STOP;
            };
            // Hold still near it, beam it and fill it, reeling it onto a free mount
            // meanwhile (where it fills on).
            let course = cockpit.steer(
                world,
                cockpit.velocity,
                target.0,
                config.cruise_speed * 0.6,
                6.0,
            );
            next.aim = target.0 - cockpit.here;
            let holding = cockpit.beam.target() == Some(canister);
            next.beam = beam_onto(
                cockpit.beam,
                canister,
                cockpit.barrel,
                next.aim,
                config.fire_tolerance,
                world.beam_config.range * 0.5,
            );
            next.inventory =
                best_kind
                    .filter(|_| holding)
                    .map(|kind| InventoryAction::FillCanister {
                        canister: CarriedCanister::Towed(canister),
                        kind,
                    });
            if holding && cockpit.mounts.has_free_mount() {
                next.reel = 1.0;
            }
            next.brake = holding;
            course
        }
    }
}

/// To within reach of the spot on the rock, turret on it, the beam off: it would tear the
/// machine off. `items` sets it.
fn set_machine(
    cockpit: &Cockpit,
    world: &FlightWorld,
    next: &mut ShipInput,
    kind: MachineKind,
    rock: Entity,
    surface: Vec2,
) -> FlightCourse {
    /// How far (m) to the side of the spot a pilot stays to set a depot: with its collectors it
    /// needs all the room above it.
    const BESIDE_A_DEPOT: f32 = 6.5;
    let config = &world.config;
    let Some(surface) = surface_near(world, rock, surface) else {
        return FlightCourse::STOP;
    };
    next.aim = surface.point - cockpit.here;
    let side = surface.normal.perp();
    let aside = match kind {
        MachineKind::CanisterDepot => {
            side * BESIDE_A_DEPOT.copysign((cockpit.here - surface.point).dot(side))
        }
        MachineKind::Rig(_) | MachineKind::Sentry | MachineKind::Synthesizer => Vec2::ZERO,
    };
    let station = surface.off(config.mining_standoff) + aside;
    let speed = config.cruise_speed * 0.6;
    cockpit.steer(world, cockpit.velocity, station, speed, 6.0)
}

/// Back to the rig's side of its rock; once it sees a canister there, take that.
fn tend_rig(
    cockpit: &Cockpit,
    world: &FlightWorld,
    next: &mut ShipInput,
    rig: Entity,
    canister: Option<Entity>,
) -> FlightCourse {
    let config = &world.config;
    if let Some(canister) = canister.filter(|canister| world.canisters.contains(*canister)) {
        return take_canister(cockpit, world, next, canister);
    }
    let Some(surface) = cockpit
        .machines
        .iter()
        .find(|own| own.machine == rig)
        .and_then(|own| surface_near(world, own.rock, own.anchor))
    else {
        return FlightCourse::STOP;
    };
    let station = surface.off(config.mining_standoff * 2.0);
    next.aim = surface.point - cockpit.here;
    cockpit.steer(world, cockpit.velocity, station, config.cruise_speed, 6.0)
}

/// Beam the canister and reel it onto a free mount, or empty it into the hold.
fn take_canister(
    cockpit: &Cockpit,
    world: &FlightWorld,
    next: &mut ShipInput,
    canister: Entity,
) -> FlightCourse {
    let config = &world.config;
    let Ok((target, _)) = world.bodies.get(canister) else {
        return FlightCourse::STOP;
    };
    next.aim = target.0 - cockpit.here;
    next.beam = beam_onto(
        cockpit.beam,
        canister,
        cockpit.barrel,
        next.aim,
        config.fire_tolerance,
        world.beam_config.range * 0.5,
    );
    if cockpit.beam.target() == Some(canister) {
        next.brake = true;
        if cockpit.mounts.has_free_mount() {
            next.reel = 1.0;
        } else {
            next.inventory = world
                .canisters
                .get(canister)
                .ok()
                .and_then(|canister| canister.crystals.best_kind())
                .map(|kind| InventoryAction::EmptyCanister {
                    canister: CarriedCanister::Towed(canister),
                    kind,
                });
        }
    }
    let speed = config.cruise_speed * 0.6;
    cockpit.steer(world, cockpit.velocity, target.0, speed, 6.0)
}

/// Where it gets at the machine, its own or a rival's, beam it, throw out what has to go to make
/// room for it, and hold still while it packs it up.
fn pack_machine(
    cockpit: &Cockpit,
    world: &FlightWorld,
    next: &mut ShipInput,
    machine: Entity,
) -> FlightCourse {
    /// This near (m) to its station it starts.
    const NEAR_ENOUGH: f32 = 4.0;
    let config = &world.config;
    let Ok((_, what, target, rotation)) = world.machines.get(machine) else {
        return FlightCourse::STOP;
    };
    let body = world.machine_bodies.of(what.kind);
    let access = PackingAccess::to(what.kind, body, target, rotation, cockpit.here, config);
    let station = access.station;
    next.aim = access.spot - cockpit.here;
    // The station turns with the rock, but once it has the machine it stays.
    let on_beam = cockpit.beam.target() == Some(machine);
    next.beam = (on_beam || station.distance(cockpit.here) <= NEAR_ENOUGH)
        && beam_onto(
            cockpit.beam,
            machine,
            cockpit.barrel,
            next.aim,
            config.fire_tolerance,
            world.beam_config.range * 0.5,
        );
    if on_beam {
        next.brake = true;
        match cockpit.sense.room_for(Thing::Item(what.kind.item())) {
            Room::Fits => next.attach = true,
            // A press acts once, so it lets go every other tick to press again.
            Room::Drop(action) if world.tick.0.is_multiple_of(2) => next.inventory = Some(action),
            Room::Drop(_) | Room::None => {}
        }
        return FlightCourse::STOP;
    }
    let speed = config.cruise_speed * 0.6;
    cockpit.steer(world, cockpit.velocity, station, speed, 6.0)
}

/// How a pilot gets at a machine to pack it up, with nothing beside it in the way of the beam.
pub(super) struct PackingAccess {
    /// Where it holds still.
    pub station: Vec2,
    /// What its beam takes hold of.
    pub spot: Vec2,
}

impl PackingAccess {
    /// Off its outer end; one with moorings, where collectors wait off that end, from the side
    /// nearer to `here`, above the canisters.
    pub fn to(
        kind: MachineKind,
        body: &MachineBody,
        position: &Position,
        rotation: &Rotation,
        here: Vec2,
        config: &AiConfig,
    ) -> Self {
        /// How far (m) below its outer end the beam takes hold of its flank.
        const BELOW_THE_END: f32 = 0.5;
        let (spot, away) = match kind {
            MachineKind::Rig(_) | MachineKind::Sentry => (Vec2::ZERO, Vec2::Y),
            MachineKind::CanisterDepot | MachineKind::Synthesizer => {
                let side = (rotation.inverse() * (here - position.0)).x.signum();
                (Vec2::Y * (body.half_size.y - BELOW_THE_END), Vec2::X * side)
            }
        };
        Self {
            station: position.0 + *rotation * (spot + away * config.mining_standoff * 1.8),
            spot: position.0 + *rotation * spot,
        }
    }
}

/// To its post, quietly, then hold still there, looking around.
fn guard(cockpit: &Cockpit, world: &FlightWorld, next: &mut ShipInput, post: Vec2) -> FlightCourse {
    let course = cockpit.steer(
        world,
        cockpit.velocity,
        post,
        world.config.cruise_speed,
        6.0,
    );
    next.aim = if course.velocity.length() > 1.0 {
        course.velocity
    } else {
        cockpit.barrel
    };
    course
}

/// Keep pace at a standoff on our side, lead it and keep up a steady fire.
fn raid(
    cockpit: &Cockpit,
    world: &FlightWorld,
    next: &mut ShipInput,
    transport: Entity,
) -> FlightCourse {
    let config = &world.config;
    let Ok((target, target_velocity)) = world.bodies.get(transport) else {
        return FlightCourse::STOP;
    };
    let target_velocity = target_velocity.map_or(Vec2::ZERO, |v| v.0);
    let intercept = cockpit.intercept(world, target.0, target_velocity);
    next.aim = Rot2::radians(cockpit.aim_error) * intercept;
    let on_target = cockpit.on_target(next.aim, config.fire_tolerance)
        && cockpit.in_range(intercept.length())
        && intercept.length() < config.raid_standoff * 2.0;
    next.fire =
        world
            .weapon_configs
            .sustained_trigger(cockpit.weapons.active(), on_target, world.tick.0);
    let offset = target.0 - cockpit.here;
    let station = target.0 - offset.normalize_or(Vec2::X) * config.raid_standoff;
    let relative_velocity = target_velocity - cockpit.velocity;
    cockpit.steer(world, -relative_velocity, station, config.cruise_speed, 6.0)
}

/// Beam the canister, tow it to just off the transport's hull and let the transport draw
/// it in.
fn bank(
    cockpit: &Cockpit,
    world: &FlightWorld,
    next: &mut ShipInput,
    canister: Entity,
    transport: Entity,
) -> FlightCourse {
    let config = &world.config;
    let (Ok((target, _)), Ok((_, transport_position, rotation))) =
        (world.bodies.get(canister), world.transports.get(transport))
    else {
        return FlightCourse::STOP;
    };
    next.aim = target.0 - cockpit.here;
    if cockpit.beam.target() == Some(canister) {
        let hull = world.transport_config.nearest_hull_point(
            transport_position.0,
            *rotation,
            cockpit.here,
        );
        let outward = (cockpit.here - hull).normalize_or(Vec2::X);
        let station = hull + outward * config.bank_standoff;
        next.beam = true;
        next.reel = 1.0;
        cockpit.steer(
            world,
            cockpit.velocity,
            station,
            config.cruise_speed * 0.5,
            6.0,
        )
    } else {
        next.beam = beam_onto(
            cockpit.beam,
            canister,
            cockpit.barrel,
            next.aim,
            config.fire_tolerance,
            world.beam_config.range * 0.5,
        );
        cockpit.steer(
            world,
            cockpit.velocity,
            target.0,
            config.cruise_speed * 0.6,
            6.0,
        )
    }
}

/// Fly at the pickup, beam it on the way and take it, once it has made room for it. While its beam takes the pickup in, it needs no other press.
fn collect(
    cockpit: &Cockpit,
    world: &FlightWorld,
    next: &mut ShipInput,
    pickup: Entity,
) -> FlightCourse {
    let config = &world.config;
    let Ok((target, _)) = world.bodies.get(pickup) else {
        return FlightCourse::STOP;
    };
    next.aim = target.0 - cockpit.here;
    if let Ok(contents) = world.pickups.get(pickup) {
        next.beam = beam_onto(
            cockpit.beam,
            pickup,
            cockpit.barrel,
            next.aim,
            config.fire_tolerance,
            world.beam_config.range * 0.5,
        );
        if cockpit.beam.target() == Some(pickup) && cockpit.beam.taking_in().is_none() {
            next.inventory = cockpit.press_for(
                world,
                cockpit.sense.room_for(contents.thing()),
                InventoryAction::Take(pickup),
            );
        }
    }
    cockpit.steer(
        world,
        cockpit.velocity,
        target.0,
        config.cruise_speed * 0.6,
        4.0,
    )
}

/// Keep a standoff from the drifting hull on our side and beam the hatch nearest to us; with
/// the beam on it, take what it wants from the open hatches.
fn salvage(
    cockpit: &Cockpit,
    world: &FlightWorld,
    next: &mut ShipInput,
    body: Entity,
) -> FlightCourse {
    let config = &world.config;
    let here = cockpit.here;
    let Ok((derelict, contents, body_position, rotation, body_velocity)) =
        world.derelicts.get(body)
    else {
        return FlightCourse::STOP;
    };
    // What it wants from the open hatches, each with its press.
    let wanted: Vec<(usize, HatchPart, Room)> = (0..derelict.spots.len())
        .filter(|&spot| derelict.spots[spot].state == SpotState::Open)
        .flat_map(|spot| {
            let parts = cockpit.sense.wanted_parts(contents.of(spot));
            parts.map(move |(part, room)| (spot, part, room))
        })
        .collect();
    let Some(spot) = derelict
        .nearest_sealed_spot(here, body_position, rotation)
        .or(wanted.first().map(|(spot, ..)| *spot))
    else {
        return FlightCourse::STOP;
    };
    let hatch = derelict.spot_position(spot, body_position, rotation);
    let outward = (here - body_position.0).normalize_or(Vec2::X);
    let station = body_position.0
        + outward * (derelict.kind.bounding_radius(&world.modules) + config.salvage_standoff);
    let relative_velocity = cockpit.velocity - body_velocity.0;
    let course = cockpit.steer(
        world,
        relative_velocity,
        station,
        config.cruise_speed * 0.6,
        6.0,
    );
    next.aim = hatch - here;
    // Let go of anything else the beam caught (a rock in the way), then fire again.
    next.beam = match *cockpit.beam {
        TractorBeam::Attached { target, .. } => target == body,
        TractorBeam::Broken => false,
        TractorBeam::Idle | TractorBeam::Searching { .. } => {
            hatch.distance(here) < world.beam_config.range * 0.9
        }
    };
    if cockpit.beam.target() == Some(body)
        && let Some(&(spot, part, room)) = wanted.first()
    {
        next.inventory = cockpit.press_for(
            world,
            room,
            InventoryAction::TakeFromHatch {
                derelict: body,
                spot,
                part,
            },
        );
    }
    course
}

/// Head for the rock, beam it and press Attach, which flies the ship in, clamps it on and
/// drills. If a sentry comes to cover it there, it lets go of the rock.
fn mine(
    cockpit: &Cockpit,
    world: &FlightWorld,
    next: &mut ShipInput,
    asteroid: Entity,
    sentries: &[KnownSentry],
) -> FlightCourse {
    let config = &world.config;
    let here = cockpit.here;
    let Some(surface) = nearest_safe_surface(cockpit, world, asteroid, sentries) else {
        return FlightCourse::STOP;
    };
    next.aim = surface.point - here;
    match *cockpit.clamp {
        Clamp::Approaching { .. }
        | Clamp::Gripping { .. }
        | Clamp::Clamped {
            drill: Drill::Drilling { .. },
            ..
        } => {
            // It lets go, to go on where the rock shields it.
            let is_covered = sentries
                .iter()
                .any(|sentry| sentry.reaches(&world.sentry_config, *world.tick, here, 0.0));
            next.let_go = is_covered && !cockpit.let_go_held;
            FlightCourse::STOP
        }
        // Done: it lets go whatever its goal ([`fly_to_goals`]).
        Clamp::Clamped {
            drill: Drill::Idle | Drill::Retracting { .. },
            ..
        }
        | Clamp::Releasing { .. } => FlightCourse::STOP,
        Clamp::Open => {
            let station = surface.off(config.mining_standoff);
            let course = cockpit.steer(
                world,
                cockpit.velocity,
                station,
                config.cruise_speed * 0.6,
                6.0,
            );
            // The drill bites where the beam holds the rock, so that has to be safe too.
            let holds_safely = match *cockpit.beam {
                TractorBeam::Attached {
                    target,
                    local_anchor,
                    ..
                } => {
                    target == asteroid
                        && surface_near(world, asteroid, local_anchor)
                            .is_some_and(|held| is_safe(&held, world, sentries))
                }
                TractorBeam::Idle | TractorBeam::Searching { .. } | TractorBeam::Broken => false,
            };
            // Let go of the rock if the beam caught it where a sentry covers it.
            next.beam = if cockpit.beam.target() == Some(asteroid) {
                holds_safely
            } else {
                beam_onto(
                    cockpit.beam,
                    asteroid,
                    cockpit.barrel,
                    next.aim,
                    config.fire_tolerance,
                    world.beam_config.range * 0.5,
                )
            };
            // A fresh press: the drill starts on a press.
            next.attach = holds_safely && !cockpit.attach_held;
            course
        }
    }
}

/// The surface of `rock` nearest to the pilot that none of `sentries` covers, clear of the
/// machines there.
fn nearest_safe_surface(
    cockpit: &Cockpit,
    world: &FlightWorld,
    rock: Entity,
    sentries: &[KnownSentry],
) -> Option<RockSurface> {
    let (position, rotation, section) = world.asteroids.get(rock).ok()?;
    let is_clear_of_machines = |surface: &RockSurface| {
        world.machines.iter().all(|(entity, machine, position, _)| {
            position.0.distance(surface.point) >= machine_spacing(machine.kind)
                || !cockpit.sight.visible.contains(&entity)
        })
    };
    safe_surface(
        section,
        Isometry2d::new(position.0, Rot2::from(*rotation)),
        cockpit.here,
        sentries,
        is_clear_of_machines,
        &world.config,
        &world.sentry_config,
        *world.tick,
    )
}

/// The surface of `rock` nearest to `local_point` (in its frame).
fn surface_near(world: &FlightWorld, rock: Entity, local_point: Vec2) -> Option<RockSurface> {
    let (position, rotation, section) = world.asteroids.get(rock).ok()?;
    let pose = Isometry2d::new(position.0, Rot2::from(*rotation));
    RockSurface::nearest(section, pose, local_point)
}

fn is_safe(surface: &RockSurface, world: &FlightWorld, sentries: &[KnownSentry]) -> bool {
    surface.is_safe(sentries, &world.config, &world.sentry_config, *world.tick)
}

fn wander(
    cockpit: &Cockpit,
    world: &FlightWorld,
    next: &mut ShipInput,
    point: Vec2,
) -> FlightCourse {
    let course = cockpit.steer(
        world,
        cockpit.velocity,
        point,
        world.config.cruise_speed * 0.6,
        8.0,
    );
    next.aim = course.velocity;
    course
}

/// A point on a rock's surface and the outward normal there, both in world space.
#[derive(Debug, Clone, Copy)]
pub(super) struct RockSurface {
    pub point: Vec2,
    pub normal: Vec2,
}

impl RockSurface {
    /// The surface of the rock at `rock` nearest to `local_point` (in its frame).
    pub fn nearest(section: &CrossSection, rock: Isometry2d, local_point: Vec2) -> Option<Self> {
        let (point, normal) = section.nearest_surface(local_point)?;
        Some(Self {
            point: rock * point,
            normal: rock.rotation * normal,
        })
    }

    /// `distance` (m) off the rock here.
    fn off(&self, distance: f32) -> Vec2 {
        self.point + self.normal * distance
    }

    /// Whether no sentry the pilot knows of covers it while it mines here.
    pub fn is_safe(
        &self,
        sentries: &[KnownSentry],
        config: &AiConfig,
        sentry_config: &SentryConfig,
        tick: SimTick,
    ) -> bool {
        let station = self.off(config.mining_standoff);
        !sentries
            .iter()
            .any(|sentry| sentry.reaches(sentry_config, tick, station, config.errand_secs))
    }
}

/// The surface of a rock nearest to `here` where a ship has room to mine, out of a tight
/// bay, `has_room` for whatever it wants there, and no sentry the pilot knows of covers it
/// while it does.
#[expect(clippy::too_many_arguments)]
pub(super) fn safe_surface(
    section: &CrossSection,
    rock: Isometry2d,
    here: Vec2,
    sentries: &[KnownSentry],
    has_room: impl Fn(&RockSurface) -> bool,
    config: &AiConfig,
    sentry_config: &SentryConfig,
    tick: SimTick,
) -> Option<RockSurface> {
    /// How far apart (m) the points round the rock are that it tries, if the nearest won't do.
    const SPACING: f32 = 2.0;
    /// How much of the way out to its station has to be clear all round it there.
    const ROOM: f32 = 0.8;
    let is_safe = |surface: &RockSurface| {
        let station = rock.inverse() * surface.off(config.mining_standoff);
        section.distance(station) >= config.mining_standoff * ROOM
            && surface.is_safe(sentries, config, sentry_config, tick)
            && has_room(surface)
    };
    let nearest = RockSurface::nearest(section, rock, rock.inverse() * here)?;
    if is_safe(&nearest) {
        return Some(nearest);
    }
    // The surface's edges can be much shorter than that: walk along them.
    let mut until_next = 0.0;
    let mut points = Vec::new();
    for &[start, end] in section.surface() {
        let length = start.distance(end);
        while until_next < length {
            points.push(start.lerp(end, until_next / length));
            until_next += SPACING;
        }
        until_next -= length;
    }
    points
        .into_iter()
        .filter_map(|point| RockSurface::nearest(section, rock, point))
        .filter(is_safe)
        .min_by(|a, b| a.point.distance(here).total_cmp(&b.point.distance(here)))
}

/// Whether to hold the beam to get it onto `target`, `aim` away: keep it while it holds the
/// target, let go of anything else it caught (or a snapped beam) to fire again, and fire
/// once the barrel points at the target within `range`.
fn beam_onto(
    beam: &TractorBeam,
    target: Entity,
    barrel: Vec2,
    aim: Vec2,
    tolerance: f32,
    range: f32,
) -> bool {
    match *beam {
        TractorBeam::Attached { target: held, .. } => held == target,
        TractorBeam::Broken => false,
        TractorBeam::Idle | TractorBeam::Searching { .. } => {
            barrel.angle_to(aim).abs() < tolerance && aim.length() < range
        }
    }
}
