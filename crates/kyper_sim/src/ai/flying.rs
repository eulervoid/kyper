//! How a pilot flies to its goal: every tick it turns the goal into [`ShipInput`], one
//! function per goal, then steers around rocks and the megastructure and clear of the mines
//! it sees ([`super::steering`]).

use avian2d::prelude::*;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

use super::combat::{
    StationaryFighter, Weave, circle, dodge, face, medium_distance, preferred_distance,
    strafe_direction,
};
use super::goals::combat_weapon;
use super::loot::{LootSense, Room};
use super::steering::{avoid_mine, seek, steer_around_rocks};
use super::{AiConfig, AiGoal, AiPilot};
use crate::arena::ArenaConfig;
use crate::asteroid::Asteroid;
use crate::beam::{BeamConfig, TractorBeam};
use crate::canister::Canister;
use crate::canister_mount::CanisterMounts;
use crate::crystal::CrystalDeposit;
use crate::drill::{Drill, DrillConfig};
use crate::extraction_zone::ExtractionZone;
use crate::health::Shield;
use crate::hold::{Hold, HoldConfig};
use crate::input::{CarriedCanister, InventoryAction, ShipInput, Steering};
use crate::inventory::{InventoryConfig, within_reach};
use crate::light::Sight;
use crate::megastructure::{MegastructureOpenings, MegastructureSegment};
use crate::mine::{Mine, MineConfig};
use crate::pickup::Pickup;
use crate::rocket::RocketConfig;
use crate::salvage::{Derelict, HatchContents, SpotState};
use crate::ship::{Ship, ShipInactive, Turret};
use crate::ship_stats::ModuleConfig;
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
    mine_config: Res<'w, MineConfig>,
    rocket_config: Res<'w, RocketConfig>,
    beam_config: Res<'w, BeamConfig>,
    drill_config: Res<'w, DrillConfig>,
    hold_config: Res<'w, HoldConfig>,
    inventory_config: Res<'w, InventoryConfig>,
    modules: Res<'w, ModuleConfig>,
    arena: Res<'w, ArenaConfig>,
    openings: Res<'w, MegastructureOpenings>,
    spatial: SpatialQuery<'w, 's>,
    bodies: Query<'w, 's, (&'static Position, Option<&'static LinearVelocity>)>,
    ships: Query<'w, 's, (&'static Shield, &'static Weapons), With<Ship>>,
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
        (
            &'static Position,
            &'static Rotation,
            &'static CrystalDeposit,
        ),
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
    mines: Query<'w, 's, &'static Position, With<Mine>>,
    pickups: Query<'w, 's, &'static Pickup>,
    canisters: Query<'w, 's, &'static Canister>,
    zones: Query<'w, 's, &'static ExtractionZone>,
    obstacles: Query<'w, 's, (), Or<(With<Asteroid>, With<MegastructureSegment>)>>,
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
    /// Where the turret points.
    barrel: Vec2,
    sight: &'a Sight,
    weapons: &'a Weapons,
    hold: &'a Hold,
    mounts: &'a CanisterMounts,
    beam: &'a TractorBeam,
    drill: &'a Drill,
    /// Whether it held Drill last tick: the drill acts on a fresh press.
    drill_held: bool,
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

    /// Seek `target`, by way of an opening if the megastructure is in the way. `velocity`
    /// is the ship's, relative to whatever it keeps pace with.
    fn steer(
        &self,
        world: &FlightWorld,
        velocity: Vec2,
        target: Vec2,
        speed: f32,
        arrival_radius: f32,
    ) -> Vec2 {
        let config = &world.config;
        match world.openings.waypoint(
            self.here,
            target,
            config.megastructure_clearance,
            world.arena.radius,
        ) {
            Some(waypoint) => seek(self.here, velocity, waypoint, speed, 0.0),
            None => seek(self.here, velocity, target, speed, arrival_radius),
        }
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
            Entity,
            &AiPilot,
            &mut ShipInput,
            (&Position, &Rotation),
            &Turret,
            &LinearVelocity,
            &Sight,
            &Weapons,
            (&Hold, &CanisterMounts),
            &TractorBeam,
            &Drill,
            Has<StationaryFighter>,
        ),
        Without<ShipInactive>,
    >,
) {
    let config = &world.config;
    for (
        ship,
        pilot,
        mut input,
        (position, rotation),
        turret,
        velocity,
        sight,
        weapons,
        (hold, mounts),
        beam,
        drill,
        stationary,
    ) in &mut pilots
    {
        let weapon = weapons.active().kind();
        let cockpit = Cockpit {
            aim_error: pilot.aim_error,
            weave: pilot.weave,
            stationary,
            here: position.0,
            velocity: velocity.0,
            barrel: turret.direction(),
            sight,
            weapons,
            hold,
            mounts,
            beam,
            drill,
            drill_held: input.drill,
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
                WeaponKind::MiningLaser | WeaponKind::Cannon | WeaponKind::ChargeCannon => 0.0,
            },
        };
        let mut next = ShipInput {
            // Fight with the best weapon aboard: equip it once (a press acts once).
            inventory: pilot
                .goal
                .fights()
                .then(|| combat_weapon(weapons, hold, &world.weapon_configs))
                .filter(|&wanted| wanted != weapons.fitted())
                .map(InventoryAction::Equip),
            ..default()
        };
        // World-space thrust: AI pilots fly twin-stick (`Steering::Absolute`).
        let thrust = match pilot.goal {
            AiGoal::Idle => Vec2::ZERO,
            AiGoal::ShootSeeker { seeker } => shoot_seeker(&cockpit, &world, &mut next, seeker),
            AiGoal::ShootScout {
                scout,
                fire_from_tick,
            } => shoot_scout(&cockpit, &world, &mut next, scout, fire_from_tick),
            AiGoal::Flee {
                threat, hide_at, ..
            } => flee(&cockpit, &world, &mut next, threat, hide_at),
            AiGoal::Engage {
                enemy,
                fire_from_tick,
            } => engage(&cockpit, &world, &mut next, enemy, fire_from_tick),
            AiGoal::TakeCover {
                enemy,
                fire_from_tick,
                hide_at,
                ..
            } => take_cover(&cockpit, &world, &mut next, enemy, fire_from_tick, hide_at),
            AiGoal::Search { point, .. } => search(&cockpit, &world, &mut next, point),
            AiGoal::CallTransport { zone } => call_transport(&cockpit, &world, &mut next, zone),
            AiGoal::Evacuate { transport } => evacuate(&cockpit, &world, &mut next, transport),
            AiGoal::Stash { canister } => stash(&cockpit, &world, &mut next, canister),
            AiGoal::SetRig { rock } => set_rig(&cockpit, &world, &mut next, rock),
            AiGoal::TendRig { rock, canister } => {
                tend_rig(&cockpit, &world, &mut next, rock, canister)
            }
            AiGoal::Raid { transport } => raid(&cockpit, &world, &mut next, transport),
            AiGoal::Bank {
                canister,
                transport,
            } => bank(&cockpit, &world, &mut next, canister, transport),
            AiGoal::Collect { pickup } => collect(&cockpit, &world, &mut next, pickup),
            AiGoal::Salvage { body } => salvage(&cockpit, &world, &mut next, body),
            AiGoal::Mine { asteroid } => mine(&cockpit, &world, &mut next, asteroid),
            AiGoal::Wander { point } => wander(&cockpit, &world, &mut next, point),
        };

        // Get out of the blast of a shell or rocket coming at it. It sees a shot while it
        // sees who fired it, like a player.
        let incoming = world
            .projectiles
            .iter()
            .filter(|(projectile, ..)| !stationary && sight.visible.contains(&projectile.shooter))
            .find_map(|(projectile, shot_position, shot_velocity)| {
                dodge(
                    projectile,
                    shot_position.0,
                    shot_velocity.0,
                    cockpit.here,
                    velocity.0,
                    *world.tick,
                    pilot.dodge_reaction_ticks,
                    config,
                    &world.rocket_config,
                )
            });
        // Circling an enemy, it keeps its nose on it.
        let facing = if let AiGoal::Engage { enemy, .. } = pilot.goal
            && !stationary
            && incoming.is_none()
        {
            let enemy = world.bodies.get(enemy).ok();
            enemy.map(|(enemy_position, _)| enemy_position.0 - cockpit.here)
        } else {
            None
        };
        let wanted = incoming.unwrap_or(thrust);

        // Steer around rocks (except the one being mined or getting a rig) and the megastructure in the way.
        let mining =
            if let AiGoal::Mine { asteroid } | AiGoal::SetRig { rock: asteroid } = pilot.goal {
                Some(asteroid)
            } else {
                None
            };
        // A drill busy on a rock the pilot no longer mines is aborted: a fresh press.
        let drill_busy = match *drill {
            Drill::Approaching { .. } | Drill::Drilling { .. } => true,
            Drill::Idle | Drill::Releasing { .. } => false,
        };
        if drill_busy && drill.rock() != mining {
            next.drill = !input.drill;
        }
        let here = cockpit.here;
        let mut thrust = steer_around_rocks(&world.spatial, ship, here, velocity.0, wanted, |e| {
            world.obstacles.contains(e) && Some(e) != mining
        });

        // Keep clear of the mines in sight.
        let keep_out = world.mine_config.trigger_radius + config.mine_margin;
        for mine in sight
            .visible
            .iter()
            .filter_map(|&e| world.mines.get(e).ok())
        {
            thrust = avoid_mine(here, velocity.0, thrust, mine.0, keep_out);
        }

        next.steering = match facing {
            Some(enemy_offset) if thrust == wanted => face(enemy_offset, thrust, *rotation),
            Some(_) | None => Steering::Absolute { thrust },
        };
        input.set_if_neq(next);
    }
}

/// Perfect aim and no reaction time: a seeker is small and closes fast. Backing away buys
/// time to shoot it before it gets close.
fn shoot_seeker(
    cockpit: &Cockpit,
    world: &FlightWorld,
    next: &mut ShipInput,
    seeker: Entity,
) -> Vec2 {
    let config = &world.config;
    let Ok((target, target_velocity)) = world.bodies.get(seeker) else {
        return Vec2::ZERO;
    };
    next.aim = cockpit.intercept(world, target.0, target_velocity.map_or(Vec2::ZERO, |v| v.0));
    next.fire =
        cockpit.on_target(next.aim, config.fire_tolerance) && cockpit.in_range(next.aim.length());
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
) -> Vec2 {
    let config = &world.config;
    let Ok((target, target_velocity)) = world.bodies.get(scout) else {
        return Vec2::ZERO;
    };
    next.aim = cockpit.intercept(world, target.0, target_velocity.map_or(Vec2::ZERO, |v| v.0));
    next.fire = world.tick.0 >= fire_from_tick
        && cockpit.on_target(next.aim, config.fire_tolerance)
        && cockpit.in_range(next.aim.length());
    let offset = target.0 - cockpit.here;
    if cockpit.in_range(offset.length() * 1.5) {
        Vec2::ZERO
    } else {
        cockpit.steer(world, cockpit.velocity, target.0, config.cruise_speed, 0.0)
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
) -> Vec2 {
    let config = &world.config;
    let thrust = cockpit.steer(world, cockpit.velocity, hide_at, config.cruise_speed, 3.0);
    next.aim = thrust;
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
    thrust
}

/// Circle and weave at the distance the matchup asks for, keeping pace with the enemy, and
/// shoot.
fn engage(
    cockpit: &Cockpit,
    world: &FlightWorld,
    next: &mut ShipInput,
    enemy: Entity,
    fire_from_tick: u64,
) -> Vec2 {
    let config = &world.config;
    let (Ok((target, target_velocity)), Ok((shield, weapons))) =
        (world.bodies.get(enemy), world.ships.get(enemy))
    else {
        return Vec2::ZERO;
    };
    let target_velocity = target_velocity.map_or(Vec2::ZERO, |v| v.0);
    shoot(
        cockpit,
        world,
        next,
        target.0,
        target_velocity,
        fire_from_tick,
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
        world.arena.radius,
    ) {
        return seek(
            cockpit.here,
            cockpit.velocity,
            opening,
            config.cruise_speed,
            0.0,
        );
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
        world.arena.radius,
        &world.spatial,
        |e| world.obstacles.contains(e),
        config,
    );
    circle(
        offset,
        cockpit.velocity,
        target_velocity,
        distance,
        strafe,
        config,
    )
}

/// Full speed behind the rock, shooting at the enemy while it is in sight.
fn take_cover(
    cockpit: &Cockpit,
    world: &FlightWorld,
    next: &mut ShipInput,
    enemy: Entity,
    fire_from_tick: u64,
    hide_at: Vec2,
) -> Vec2 {
    let config = &world.config;
    let thrust = cockpit.steer(world, cockpit.velocity, hide_at, config.cruise_speed, 3.0);
    next.aim = thrust;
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
        );
    }
    thrust
}

/// Lead an enemy at `target`, misjudging it, and fire in bursts after the reaction time; the
/// laser burns for as long as it is on target.
fn shoot(
    cockpit: &Cockpit,
    world: &FlightWorld,
    next: &mut ShipInput,
    target: Vec2,
    target_velocity: Vec2,
    fire_from_tick: u64,
) {
    let config = &world.config;
    let intercept = cockpit.intercept(world, target, target_velocity);
    next.aim = Rot2::radians(cockpit.aim_error) * intercept;
    let burst_cycle = (config.burst_ticks + config.burst_pause_ticks).max(1) as u64;
    let in_burst = world
        .tick
        .0
        .checked_sub(fire_from_tick)
        .is_some_and(|since| since % burst_cycle < config.burst_ticks as u64);
    let trigger = match cockpit.weapon {
        WeaponKind::MiningLaser => true,
        WeaponKind::Cannon | WeaponKind::ChargeCannon | WeaponKind::GrenadeLauncher => in_burst,
    };
    next.fire = trigger
        && cockpit.on_target(next.aim, config.fire_tolerance)
        && cockpit.in_range(intercept.length());
}

/// Slowly, lights on, sweeping the headlight across the course on the way and all around
/// once there.
fn search(cockpit: &Cockpit, world: &FlightWorld, next: &mut ShipInput, point: Vec2) -> Vec2 {
    let config = &world.config;
    let thrust = cockpit.steer(world, cockpit.velocity, point, config.search_speed, 6.0);
    let offset = point - cockpit.here;
    let sweep = world.tick.0 as f32 / TICK_HZ as f32 * config.search_sweep_rate;
    next.aim = if offset.length() > 6.0 {
        Rot2::radians(config.search_sweep_angle * sweep.sin()) * offset
    } else {
        Vec2::from_angle(sweep)
    };
    next.lights = true;
    thrust
}

/// Into the zone the shortest way, then stop and call.
fn call_transport(
    cockpit: &Cockpit,
    world: &FlightWorld,
    next: &mut ShipInput,
    zone: Entity,
) -> Vec2 {
    let config = &world.config;
    let Ok(zone) = world.zones.get(zone) else {
        return Vec2::ZERO;
    };
    let area = zone.area();
    if area.inflate(-config.zone_inset).contains(cockpit.here) {
        next.beacon = true;
        next.brake = true;
        return Vec2::ZERO;
    }
    let inner = area.inflate(-config.zone_inset * 2.0);
    let inside = cockpit.here.clamp(inner.min, inner.max);
    let thrust = cockpit.steer(world, cockpit.velocity, inside, config.cruise_speed, 4.0);
    next.aim = thrust;
    thrust
}

/// Meet our transport: wait beside its lane at the beacon, then hold the beam on it while
/// the hold empties.
fn evacuate(cockpit: &Cockpit, world: &FlightWorld, next: &mut ShipInput, entity: Entity) -> Vec2 {
    let (config, transport_config) = (&world.config, &world.transport_config);
    let here = cockpit.here;
    let Ok((transport, transport_position, _)) = world.transports.get(entity) else {
        return Vec2::ZERO;
    };
    // The warp hurts ships in the lane, so wait beside it at the beacon, close enough to dock
    // once the transport is there.
    let meeting_point = match transport.state {
        TransportState::WarpingIn { lane, .. } => {
            let approach = lane.direction();
            let side = if approach.perp_dot(here - transport.beacon) >= 0.0 {
                1.0
            } else {
                -1.0
            };
            let clearance =
                transport_config.lane_width * 0.5 + transport_config.docking_range * 0.6;
            transport.beacon + approach.perp() * side * clearance
        }
        // Hold off the hull and keep the beam on it while the hold empties, and follow it a
        // little way as it leaves.
        TransportState::Loading { .. } | TransportState::Hauling { .. } => {
            let away = (here - transport_position.0).normalize_or(Vec2::X);
            transport_position.0 + away * config.tether_standoff
        }
        TransportState::Aborted { .. }
        | TransportState::Waiting { .. }
        | TransportState::Departing { .. }
        | TransportState::LeavingEmpty { .. } => transport.beacon,
    };
    let thrust = cockpit.steer(
        world,
        cockpit.velocity,
        meeting_point,
        config.cruise_speed,
        6.0,
    );
    next.aim = thrust;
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
    }
    thrust
}

/// Fill a canister from the hold, the most valuable kind first.
fn stash(
    cockpit: &Cockpit,
    world: &FlightWorld,
    next: &mut ShipInput,
    canister: CarriedCanister,
) -> Vec2 {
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
            Vec2::ZERO
        }
        CarriedCanister::Towed(canister) => {
            let Ok((target, _)) = world.bodies.get(canister) else {
                return Vec2::ZERO;
            };
            // Hold still near it, beam it and fill it, reeling it onto a free mount
            // meanwhile (where it fills on).
            let thrust = cockpit.steer(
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
            thrust
        }
    }
}

/// To within the rig's reach of the vein, turret on it, the beam off: it would tear the rig
/// off. `items` sets the rig.
fn set_rig(cockpit: &Cockpit, world: &FlightWorld, next: &mut ShipInput, rock: Entity) -> Vec2 {
    let config = &world.config;
    let Some((vein, outward)) = nearest_vein(cockpit.here, world, rock) else {
        return Vec2::ZERO;
    };
    next.aim = vein - cockpit.here;
    let station = vein + outward * config.mining_standoff;
    let speed = config.cruise_speed * 0.6;
    cockpit.steer(world, cockpit.velocity, station, speed, 6.0)
}

/// Back to the rig's side of its rock; once it sees a canister there, beam it and reel it onto
/// a free mount, or empty it into the hold.
fn tend_rig(
    cockpit: &Cockpit,
    world: &FlightWorld,
    next: &mut ShipInput,
    rock: Entity,
    canister: Option<Entity>,
) -> Vec2 {
    let config = &world.config;
    let speed = config.cruise_speed * 0.6;
    let Some((canister, target)) =
        canister.and_then(|canister| Some((canister, world.bodies.get(canister).ok()?.0.0)))
    else {
        let Some((vein, outward)) = nearest_vein(cockpit.here, world, rock) else {
            return Vec2::ZERO;
        };
        let station = vein + outward * config.mining_standoff * 2.0;
        let thrust = cockpit.steer(world, cockpit.velocity, station, config.cruise_speed, 6.0);
        next.aim = vein - cockpit.here;
        return thrust;
    };
    next.aim = target - cockpit.here;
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
    cockpit.steer(world, cockpit.velocity, target, speed, 6.0)
}

/// Keep pace at a standoff on our side, lead it and keep up a steady fire.
fn raid(cockpit: &Cockpit, world: &FlightWorld, next: &mut ShipInput, transport: Entity) -> Vec2 {
    let config = &world.config;
    let Ok((target, target_velocity)) = world.bodies.get(transport) else {
        return Vec2::ZERO;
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
) -> Vec2 {
    let config = &world.config;
    let (Ok((target, _)), Ok((_, transport_position, rotation))) =
        (world.bodies.get(canister), world.transports.get(transport))
    else {
        return Vec2::ZERO;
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

/// Crystals come in on contact; the rest it takes once within reach.
fn collect(cockpit: &Cockpit, world: &FlightWorld, next: &mut ShipInput, pickup: Entity) -> Vec2 {
    let config = &world.config;
    let Ok((target, _)) = world.bodies.get(pickup) else {
        return Vec2::ZERO;
    };
    let thrust = cockpit.steer(
        world,
        cockpit.velocity,
        target.0,
        config.cruise_speed * 0.6,
        4.0,
    );
    next.aim = target.0 - cockpit.here;
    if let Some(thing) = world.pickups.get(pickup).ok().and_then(Pickup::thing)
        && within_reach(
            &world.inventory_config,
            cockpit.here,
            cockpit.beam,
            pickup,
            target.0,
        )
    {
        next.inventory = cockpit.press_for(
            world,
            cockpit.sense.room_for(thing),
            InventoryAction::Take(pickup),
        );
    }
    thrust
}

/// Keep a standoff from the drifting hull on our side and beam the hatch nearest to us; with
/// the beam on it, take what it wants from the open hatches.
fn salvage(cockpit: &Cockpit, world: &FlightWorld, next: &mut ShipInput, body: Entity) -> Vec2 {
    let config = &world.config;
    let here = cockpit.here;
    let Ok((derelict, contents, body_position, rotation, body_velocity)) =
        world.derelicts.get(body)
    else {
        return Vec2::ZERO;
    };
    // The open hatches holding something it wants, each with its press.
    let wanted: Vec<(usize, Room)> = (0..derelict.spots.len())
        .filter(|&spot| derelict.spots[spot].state == SpotState::Open)
        .map(|spot| (spot, cockpit.sense.room_for_loot(contents.of(spot))))
        .filter(|(_, room)| *room != Room::None)
        .collect();
    let Some(spot) = derelict
        .nearest_sealed_spot(here, body_position, rotation)
        .or(wanted.first().map(|(spot, _)| *spot))
    else {
        return Vec2::ZERO;
    };
    let hatch = derelict.spot_position(spot, body_position, rotation);
    let outward = (here - body_position.0).normalize_or(Vec2::X);
    let station = body_position.0
        + outward * (derelict.kind.bounding_radius(&world.modules) + config.salvage_standoff);
    let relative_velocity = cockpit.velocity - body_velocity.0;
    let thrust = cockpit.steer(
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
        && let Some(&(spot, room)) = wanted.first()
    {
        next.inventory = cockpit.press_for(
            world,
            room,
            InventoryAction::TakeFromHatch {
                derelict: body,
                spot,
            },
        );
    }
    thrust
}

/// Head for the vein, beam it and press Drill; once the drill is on its way or clamped on,
/// it flies the ship.
fn mine(cockpit: &Cockpit, world: &FlightWorld, next: &mut ShipInput, asteroid: Entity) -> Vec2 {
    let config = &world.config;
    let here = cockpit.here;
    let (Ok((.., deposit)), Some((vein, outward))) = (
        world.asteroids.get(asteroid),
        nearest_vein(here, world, asteroid),
    ) else {
        return Vec2::ZERO;
    };
    next.aim = vein - here;
    match *cockpit.drill {
        Drill::Approaching { .. } | Drill::Drilling { .. } | Drill::Releasing { .. } => Vec2::ZERO,
        Drill::Idle => {
            let station = vein + outward * config.mining_standoff;
            let thrust = cockpit.steer(
                world,
                cockpit.velocity,
                station,
                config.cruise_speed * 0.6,
                6.0,
            );
            let held_by_vein = match *cockpit.beam {
                TractorBeam::Attached {
                    target,
                    local_anchor,
                    ..
                } => {
                    target == asteroid
                        && deposit
                            .nearest_vein_point(local_anchor)
                            .is_some_and(|(_, distance)| distance <= world.drill_config.vein_reach)
                }
                TractorBeam::Idle | TractorBeam::Searching { .. } | TractorBeam::Broken => false,
            };
            // Let go of the rock if the beam caught it off the vein.
            next.beam = if cockpit.beam.target() == Some(asteroid) {
                held_by_vein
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
            next.drill = held_by_vein && !cockpit.drill_held;
            thrust
        }
    }
}

/// The point of `rock`'s vein nearest to `here`, and the way out from the rock there.
fn nearest_vein(here: Vec2, world: &FlightWorld, rock: Entity) -> Option<(Vec2, Vec2)> {
    let (position, rotation, deposit) = world.asteroids.get(rock).ok()?;
    let vein = deposit
        .vein
        .iter()
        .map(|point| position.0 + *rotation * *point)
        .min_by(|a, b| a.distance(here).total_cmp(&b.distance(here)))?;
    Some((vein, (vein - position.0).normalize_or(Vec2::X)))
}

fn wander(cockpit: &Cockpit, world: &FlightWorld, next: &mut ShipInput, point: Vec2) -> Vec2 {
    let thrust = cockpit.steer(
        world,
        cockpit.velocity,
        point,
        world.config.cruise_speed * 0.6,
        8.0,
    );
    next.aim = thrust;
    thrust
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
