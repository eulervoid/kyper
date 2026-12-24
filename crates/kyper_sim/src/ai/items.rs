//! What a pilot uses from its hold (PLAN §8, §3.4). Repair kits and shield charges whatever
//! its goal, at a moment it can afford; the rest is launched or dropped for the goal, one at
//! a time, and only when it would do something: a rocket needs a clear way to its target, a
//! mine time to settle, a flare a dark spot.

use avian2d::prelude::*;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

use super::goals::tops_up;
use super::hiding::{HidingPlaces, Suspicion};
use super::{AiConfig, AiGoal, AiPilot, Finish, FleeReason};
use crate::concealment::{Optics, Surroundings};
use crate::decoy::{Decoy, DecoyConfig};
use crate::depot::DepotGround;
use crate::extraction_zone::ExtractionZone;
use crate::flare::{Flare, FlareConfig};
use crate::health::{Health, Shield};
use crate::hold::Hold;
use crate::input::ShipInput;
use crate::item::{ItemConfig, ItemKind, ItemUse};
use crate::light::{ContactKind, LightConfig, Sight};
use crate::machine::{MachineBodies, MachineConfig, MachineKind, MachineSpot};
use crate::mine::{Mine, MineConfig, Prey};
use crate::part_damage::PartConditions;
use crate::probe::{Probe, ProbeConfig};
use crate::rig::{RigRocks, rig_spot};
use crate::rocket::RocketConfig;
use crate::sentry::{SentriesAtWork, SentryConfig, sentry_spot};
use crate::ship::{ShipControls, ShipInactive, Turret};
use crate::slice::CrossSection;
use crate::survey::Survey;
use crate::transport::Transport;
use crate::{SimTick, TICK_HZ};

/// Room (m) either side of a rocket's or decoy's course that must be clear of solid bodies.
const COURSE_CLEARANCE: f32 = 0.5;

/// How far (m) from a machine's centre a pilot must be to set it: clear of both hulls.
const MACHINE_CLEARANCE: f32 = 3.5;

/// What using items takes from the world, besides the pilots' own ships.
#[derive(SystemParam)]
pub(crate) struct ItemWorld<'w, 's> {
    tick: Res<'w, SimTick>,
    config: Res<'w, AiConfig>,
    item_config: Res<'w, ItemConfig>,
    light_config: Res<'w, LightConfig>,
    rocket_config: Res<'w, RocketConfig>,
    mine_config: Res<'w, MineConfig>,
    decoy_config: Res<'w, DecoyConfig>,
    flare_config: Res<'w, FlareConfig>,
    probe_config: Res<'w, ProbeConfig>,
    machine_config: Res<'w, MachineConfig>,
    machine_bodies: MachineBodies<'w>,
    sentry_config: Res<'w, SentryConfig>,
    depot_ground: DepotGround<'w, 's>,
    sentries_at_work: Query<'w, 's, &'static SentriesAtWork>,
    surroundings: Surroundings<'w, 's>,
    hiding: HidingPlaces<'w, 's>,
    spatial: SpatialQuery<'w, 's>,
    /// What blocks a course and is always in view: rocks, derelicts, the megastructure,
    /// transports.
    solids: Query<'w, 's, (), Or<(With<CrossSection>, With<Transport>)>>,
    /// What a rocket is fired at: ships and transports.
    targets: Query<
        'w,
        's,
        (
            &'static Position,
            &'static LinearVelocity,
            &'static ColliderAabb,
            &'static Shield,
            &'static Health,
            Option<&'static ShipControls>,
        ),
        Without<ShipInactive>,
    >,
    transports: Query<'w, 's, &'static Transport>,
    /// Who might be watching: ships and the Guards' scouts.
    observers: Query<'w, 's, &'static Position, Prey>,
    mines: Query<'w, 's, &'static Position, With<Mine>>,
    decoys: Query<'w, 's, &'static Decoy>,
    flares: Query<'w, 's, &'static Position, With<Flare>>,
    probes: Query<'w, 's, &'static Probe>,
    zones: Query<'w, 's, &'static ExtractionZone>,
    rocks: RigRocks<'w, 's>,
}

impl ItemWorld<'_, '_> {
    /// How far (m) the way from `from` along `direction` is clear of solid bodies other than
    /// `target`, `range` at most.
    fn clear_distance(
        &self,
        from: Vec2,
        direction: Vec2,
        range: f32,
        target: Option<Entity>,
    ) -> f32 {
        let Ok(direction) = Dir2::new(direction) else {
            return 0.0;
        };
        self.spatial
            .cast_shape_predicate(
                &Collider::circle(COURSE_CLEARANCE),
                from,
                0.0,
                direction,
                &ShapeCastConfig::from_max_distance(range),
                &SpatialQueryFilter::default(),
                &|body| Some(body) != target && self.solids.contains(body),
            )
            .map_or(range, |hit| hit.distance)
    }

    /// Whether a solid body stands between `from` and `to`.
    fn covered(&self, from: Vec2, to: Vec2) -> bool {
        self.surroundings
            .blocked(from, to, &SpatialQueryFilter::default())
    }
}

/// A press of the item button: one launched along `aim`, or dropped or used where the ship is.
struct Launch {
    kind: ItemKind,
    aim: Option<Vec2>,
}

impl Launch {
    fn along(kind: ItemKind, aim: Vec2) -> Self {
        Self {
            kind,
            aim: Some(aim),
        }
    }

    fn dropped(kind: ItemKind) -> Self {
        Self { kind, aim: None }
    }
}

/// An enemy as a pilot knows it: where it is, or was when the pilot lost it.
struct KnownEnemy {
    position: Vec2,
    velocity: Vec2,
    in_sight: bool,
}

impl KnownEnemy {
    /// How fast (m/s) it flies towards `point`.
    fn closing_speed(&self, point: Vec2) -> f32 {
        self.velocity
            .dot((point - self.position).normalize_or_zero())
    }
}

/// A pilot looking through its hold.
struct Carrier<'a> {
    ship: Entity,
    here: Vec2,
    velocity: Vec2,
    /// Where the hull points: mines drop out of the back.
    forward: Vec2,
    turret: &'a Turret,
    hold: &'a Hold,
    item_use: &'a ItemUse,
    shield: &'a Shield,
    health: &'a Health,
    parts: &'a PartConditions,
    sight: &'a Sight,
    survey: &'a Survey,
    optics: &'a Optics,
    /// The enemies it saw, lost or heard lately.
    suspicions: &'a [Suspicion],
    /// Its misjudgement of where to aim (rad), for rockets as for its gun.
    aim_error: f32,
}

/// Repair and recharge at a good moment, else launch or drop what serves the goal. Runs
/// after `fly_to_goals`, which releases the button every tick.
pub(crate) fn use_items(
    world: ItemWorld,
    mut pilots: Query<
        (
            Entity,
            &mut AiPilot,
            &mut ShipInput,
            &ItemUse,
            (&Position, &LinearVelocity, &Rotation, &Turret),
            (&Hold, &Shield, &Health, &PartConditions),
            (&Sight, &Optics, &Survey),
        ),
        Without<ShipInactive>,
    >,
) {
    let tick = world.tick.0;
    for (
        ship,
        mut pilot,
        mut input,
        item_use,
        (position, velocity, rotation, turret),
        (hold, shield, health, parts),
        (sight, optics, survey),
    ) in &mut pilots
    {
        let carrier = Carrier {
            ship,
            here: position.0,
            velocity: velocity.0,
            forward: *rotation * Vec2::Y,
            turret,
            hold,
            item_use,
            shield,
            health,
            parts,
            sight,
            survey,
            optics,
            suspicions: &pilot.suspicions,
            aim_error: pilot.aim_error,
        };
        let repair = match item_use {
            ItemUse::Using { .. } => None,
            ItemUse::Idle => carrier.repair(&world, pilot.goal),
        };
        if let Some(kind) = repair {
            input.use_item = Some(kind);
            continue;
        }
        if tick < pilot.next_launch_tick {
            continue;
        }
        let Some(launch) = carrier.launch(&world, pilot.goal) else {
            continue;
        };
        input.use_item = Some(launch.kind);
        // The turret snaps to the aim, so aiming for this one tick is enough.
        if let Some(aim) = launch.aim {
            input.aim = aim;
        }
        pilot.next_launch_tick = tick + world.config.launch_pause_ticks as u64;
    }
}

impl Carrier<'_> {
    fn has(&self, kind: ItemKind) -> bool {
        self.hold.count(kind) > 0
    }

    /// The first of `kinds` it carries.
    fn first_of<const N: usize>(&self, kinds: [ItemKind; N]) -> Option<ItemKind> {
        kinds.into_iter().find(|&kind| self.has(kind))
    }

    /// A shield charge for a broken shield, a repair kit for main parts low
    /// or a part about to break. Using one exposes
    /// the ship for a moment, so it waits until no enemy it knows of could see it. It can't
    /// wait with the main parts nearly gone; nor can the shield in a fight, where the pilot is
    /// seen anyway. In cover it uses every charge the shield has room for.
    fn repair(&self, world: &ItemWorld, goal: AiGoal) -> Option<ItemKind> {
        let config = &world.config;
        let main = self.health.fraction();
        let part_failing = self
            .parts
            .mendable()
            .any(|part| part.fraction() < config.repair_part_below);
        let in_cover = matches!(goal, AiGoal::TakeCover { .. });
        let room = self.shield.is_broken()
            || in_cover && tops_up(self.shield, world.item_config.shield_charge_amount);
        let recharge = room && self.has(ItemKind::ShieldCharge);
        let repair = (main < config.repair_below || part_failing) && self.has(ItemKind::RepairKit);
        if !recharge && !repair {
            return None;
        }
        let at_once = main < config.repair_at_once_below || self.unwatched(world);
        let in_fight = in_cover
            || matches!(goal, AiGoal::Engage { .. })
            || self
                .watchers(world)
                .any(|enemy| enemy.distance(self.here) < config.cornered_range);
        if recharge && (at_once || in_fight) {
            Some(ItemKind::ShieldCharge)
        } else if repair && at_once {
            Some(ItemKind::RepairKit)
        } else {
            None
        }
    }

    /// Where the enemies in its sight are.
    fn watchers<'a>(&'a self, world: &'a ItemWorld) -> impl Iterator<Item = Vec2> + 'a {
        self.sight
            .visible
            .iter()
            .filter_map(|&e| world.observers.get(e).ok())
            .map(|position| position.0)
    }

    /// Whether no enemy it knows of could see it while it exposes itself: none in sight, and
    /// cover or a long way between it and those it lost or heard.
    fn unwatched(&self, world: &ItemWorld) -> bool {
        self.watchers(world).next().is_none()
            && world
                .hiding
                .is_hidden_from_all(self.suspicions, self.here, true)
    }

    /// What it launches or drops for `goal`, if that would do something now.
    fn launch(&self, world: &ItemWorld, goal: AiGoal) -> Option<Launch> {
        match goal {
            AiGoal::Engage {
                enemy,
                fire_from_tick,
                finish,
            } if world.tick.0 >= fire_from_tick => {
                let may_blow_it_up = match finish {
                    Finish::Sure => true,
                    Finish::Careful { .. } => self.shield_takes_rocket(world, enemy),
                };
                self.stop_escaping(world, enemy).or_else(|| {
                    may_blow_it_up
                        .then(|| self.rocket(world, ItemKind::Rocket, enemy))
                        .flatten()
                })
            }
            AiGoal::Flee {
                threat,
                reason,
                hide_at,
                ..
            } => self
                .warp_out(threat, reason)
                .or_else(|| self.get_away(world, threat, hide_at)),
            AiGoal::Search { point, .. } => self
                .probe_for_lost_enemy(world, point)
                .or_else(|| self.flare(world, point)),
            // Launching one exposes it.
            AiGoal::CallTransport { zone } => self
                .unwatched(world)
                .then(|| self.probe_zone(world, zone))
                .flatten(),
            AiGoal::Raid { transport } => {
                let loaded = world
                    .transports
                    .get(transport)
                    .is_ok_and(|transport| !transport.load().is_empty());
                loaded
                    .then(|| self.rocket(world, ItemKind::Rocket, transport))
                    .flatten()
            }
            AiGoal::SetMachine {
                kind,
                rock,
                surface,
            } => self.machine(world, kind, rock, surface),
            AiGoal::Mine { .. } | AiGoal::Wander { .. } => self.prospect(world),
            AiGoal::Engage { .. }
            | AiGoal::TakeCover { .. }
            | AiGoal::Ambush { .. }
            | AiGoal::Idle
            | AiGoal::ShootSeeker { .. }
            | AiGoal::ShootScout { .. }
            | AiGoal::ShootDrone { .. }
            | AiGoal::Evacuate { .. }
            | AiGoal::Stash { .. }
            | AiGoal::TendRig { .. }
            | AiGoal::PackMachine { .. }
            | AiGoal::StealMachine { .. }
            | AiGoal::TakeCanister { .. }
            | AiGoal::Guard { .. }
            | AiGoal::Bank { .. }
            | AiGoal::Collect { .. }
            | AiGoal::Salvage { .. } => None,
        }
    }

    /// Where `enemy` is if it is in sight, otherwise where it was when the pilot lost it.
    fn known_enemy(&self, world: &ItemWorld, enemy: Entity) -> Option<KnownEnemy> {
        if self.sight.visible.contains(&enemy) {
            let (position, velocity, ..) = world.targets.get(enemy).ok()?;
            return Some(KnownEnemy {
                position: position.0,
                velocity: velocity.0,
                in_sight: true,
            });
        }
        let contact = self.sight.contact(enemy)?;
        Some(KnownEnemy {
            position: contact.position,
            velocity: contact.velocity,
            in_sight: false,
        })
    }

    /// An EMP rocket for an enemy it fights that flies away.
    fn stop_escaping(&self, world: &ItemWorld, enemy: Entity) -> Option<Launch> {
        let known = self.known_enemy(world, enemy)?;
        (known.closing_speed(self.here) <= -world.config.chase_speed)
            .then(|| self.rocket(world, ItemKind::EmpRocket, enemy))
            .flatten()
    }

    /// Whether the shield of `enemy` has enough left for a rocket's whole blast, so that the
    /// rocket doesn't destroy the ship even if the pilot's gun hits it meanwhile.
    fn shield_takes_rocket(&self, world: &ItemWorld, enemy: Entity) -> bool {
        world
            .targets
            .get(enemy)
            .is_ok_and(|(_, _, _, shield, ..)| shield.charge >= world.rocket_config.blast.damage)
    }

    /// A rocket at `target`, led by its flight time and off by the pilot's aim error, if it
    /// would do something there: within range, out of its own blast, no solid body in the way,
    /// and the target worth it (enough left of it to destroy, or controls to disable).
    fn rocket(&self, world: &ItemWorld, kind: ItemKind, target: Entity) -> Option<Launch> {
        let config = &world.config;
        // Transports are always in view, ships only in sight.
        let in_view = self.sight.visible.contains(&target) || world.transports.contains(target);
        if !self.has(kind) || !in_view {
            return None;
        }
        let (position, velocity, bounds, shield, health, controls) =
            world.targets.get(target).ok()?;
        let rocket_config = &world.rocket_config;
        let (radius, worth_it) = if kind == ItemKind::EmpRocket {
            (
                rocket_config.emp.radius,
                controls == Some(&ShipControls::Online),
            )
        } else {
            let left = shield.charge.max(0.0) + health.current;
            (
                rocket_config.blast.radius,
                left >= rocket_config.blast.damage * config.rocket_min_effect,
            )
        };
        let offset = position.0 - self.here;
        // Of the ship's velocity a rocket keeps only what is along its course.
        let carried_speed = self.velocity.dot(offset.normalize_or_zero());
        let flight_secs = rocket_config.flight_time(offset.length(), carried_speed);
        let intercept = offset + velocity.0 * flight_secs;
        let distance = intercept.length();
        // It goes off at the target's hull, this much closer than its centre.
        let hull_reach = bounds.size().max_element() * 0.5;
        let safe = distance.min(offset.length()) > radius + hull_reach + config.blast_margin;
        let aim = Rot2::radians(self.aim_error) * intercept;
        (worth_it
            && safe
            && distance <= config.rocket_range
            && world.clear_distance(self.here, aim, distance, Some(target)) >= distance)
            .then(|| Launch::along(kind, aim))
    }

    /// A warp beacon, against a `threat` in sight that would win the fight. It takes a few
    /// seconds, so not only once the shield is gone; meanwhile the pilot goes on fleeing.
    fn warp_out(&self, threat: Entity, reason: FleeReason) -> Option<Launch> {
        let in_trouble = match reason {
            FleeReason::Outmatched => self.sight.visible.contains(&threat),
            FleeReason::Stalemate => false,
        };
        (in_trouble && *self.item_use == ItemUse::Idle && self.has(ItemKind::WarpBeacon))
            .then(|| Launch::dropped(ItemKind::WarpBeacon))
    }

    /// Fleeing from `threat`: stop it with a rocket if it gives chase, mine its way, vanish in
    /// smoke; once out of its sight, send a decoy off elsewhere.
    fn get_away(&self, world: &ItemWorld, threat: Entity, hide_at: Vec2) -> Option<Launch> {
        let known = self.known_enemy(world, threat);
        let in_sight = known.as_ref().is_some_and(|enemy| enemy.in_sight);
        let chased = known.as_ref().is_some_and(|enemy| {
            enemy.in_sight && enemy.closing_speed(self.here) >= world.config.chase_speed
        });
        chased
            .then(|| self.rocket(world, ItemKind::EmpRocket, threat))
            .flatten()
            .or_else(|| self.mine(world, known.as_ref()))
            .or_else(|| {
                chased
                    .then(|| self.rocket(world, ItemKind::Rocket, threat))
                    .flatten()
            })
            .or_else(|| {
                (in_sight && self.has(ItemKind::Smoke)).then(|| Launch::dropped(ItemKind::Smoke))
            })
            .or_else(|| self.decoy(world, known.as_ref(), hide_at))
    }

    /// A mine out of the back, for `threat` to run into: in the path of one that chases the
    /// pilot, or in a choke the pilot leaves through. Only if the mine is live by the time
    /// the threat gets there, and no other mine is there already.
    fn mine(&self, world: &ItemWorld, threat: Option<&KnownEnemy>) -> Option<Launch> {
        let config = &world.config;
        let kind = self.first_of([ItemKind::EmpMine, ItemKind::Mine])?;
        let settle_secs = world.mine_config.settle_ticks as f32 / TICK_HZ as f32;
        let mined = self
            .sight
            .visible
            .iter()
            .filter_map(|&e| world.mines.get(e).ok())
            .any(|mine| mine.0.distance(self.here) < config.mine_spacing);
        if mined {
            return None;
        }
        let behind = |enemy: &KnownEnemy| {
            self.forward
                .dot((self.here - enemy.position).normalize_or_zero())
                > 0.5
        };
        let in_its_path = threat.is_some_and(|enemy| {
            let closing_speed = enemy.closing_speed(self.here);
            let heads_here = closing_speed >= config.chase_speed
                && closing_speed >= 0.8 * enemy.velocity.length();
            enemy.in_sight
                && heads_here
                && behind(enemy)
                && enemy.position.distance(self.here) >= closing_speed * settle_secs
        });
        let left_behind = threat.is_none_or(|enemy| {
            let speed = enemy.velocity.length().max(config.cruise_speed);
            behind(enemy) && enemy.position.distance(self.here) >= speed * settle_secs
        });
        (in_its_path || (left_behind && self.in_choke(world))).then(|| Launch::dropped(kind))
    }

    /// Whether it flies through a gap between solid bodies no wider than `choke_width`.
    fn in_choke(&self, world: &ItemWorld) -> bool {
        let width = world.config.choke_width;
        let Ok(course) = Dir2::new(self.velocity) else {
            return false;
        };
        let gap: f32 = [course.perp(), -course.perp()]
            .into_iter()
            .map(|side| world.clear_distance(self.here, side, width, None))
            .sum();
        // A side without a wall is clear for the whole width.
        gap < width
    }

    /// A decoy once it broke contact with `threat`, which searches where it hears something:
    /// back and to the side of the pilot's own course, whichever way is clear for longest.
    /// Launching exposes the ship, so it waits for cover between it and the threat.
    fn decoy(
        &self,
        world: &ItemWorld,
        threat: Option<&KnownEnemy>,
        hide_at: Vec2,
    ) -> Option<Launch> {
        let config = &world.config;
        let hidden =
            threat.is_some_and(|enemy| !enemy.in_sight && world.covered(enemy.position, self.here));
        let flying = world.decoys.iter().any(|decoy| decoy.owner == self.ship);
        if !self.has(ItemKind::Decoy) || !hidden || flying {
            return None;
        }
        let course = if self.velocity.length() > 1.0 {
            self.velocity
        } else {
            hide_at - self.here
        }
        .normalize_or(self.forward);
        [135.0_f32, -135.0, 90.0, -90.0]
            .into_iter()
            .map(|degrees| {
                let aim = Rot2::degrees(degrees) * course;
                // It keeps the ship's velocity.
                let flight = self.velocity + aim * world.decoy_config.launch_speed;
                let clear =
                    world.clear_distance(self.here, flight, config.decoy_clear_range * 2.0, None);
                (aim, clear)
            })
            .filter(|&(_, clear)| clear >= config.decoy_clear_range)
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(aim, _)| Launch::along(ItemKind::Decoy, aim))
    }

    /// A flare to `point`, if it is dark there, the way is clear, the flare comes to hang
    /// near enough to light it, and none burns there yet. Closer than that, the headlight
    /// does.
    fn flare(&self, world: &ItemWorld, point: Vec2) -> Option<Launch> {
        let flare_config = &world.flare_config;
        if !self.has(ItemKind::Flare) {
            return None;
        }
        let offset = point - self.here;
        let distance = offset.length();
        let carried_speed = self.velocity.dot(offset.normalize_or_zero());
        let lights_it = (flare_config.coasting_distance(carried_speed) - distance).abs()
            <= flare_config.light_radius;
        let burning = world
            .flares
            .iter()
            .any(|flare| flare.0.distance(point) <= flare_config.light_radius);
        (lights_it
            && !burning
            && world.clear_distance(self.here, offset, distance, None) >= distance
            && world
                .surroundings
                .light_at(point, &SpatialQueryFilter::default())
                < world.config.flare_below_light)
            .then(|| {
                Launch::along(
                    ItemKind::Flare,
                    aim_against_drift(offset, self.velocity, flare_config.launch_speed),
                )
            })
    }

    /// A probe to `point`, where the pilot looks for an enemy it lost sight of (not for a
    /// noise).
    fn probe_for_lost_enemy(&self, world: &ItemWorld, point: Vec2) -> Option<Launch> {
        let lost_there = self.sight.contacts.iter().any(|contact| {
            contact.kind == ContactKind::LostSight
                && contact.search_point(&world.light_config).distance(point) < 1.0
        });
        lost_there.then(|| self.probe(world, point)).flatten()
    }

    /// A probe ahead to the extraction zone it brings its load to, if a ship could hide there
    /// from the pilot.
    fn probe_zone(&self, world: &ItemWorld, zone: Entity) -> Option<Launch> {
        let centre = world.zones.get(zone).ok()?.centre();
        self.could_hide(world, centre)
            .then(|| self.probe(world, centre))
            .flatten()
    }

    /// Whether the pilot would miss a quiet ship at `point`: behind something, or too dark,
    /// foggy or far away to see.
    fn could_hide(&self, world: &ItemWorld, point: Vec2) -> bool {
        let filter = SpatialQueryFilter::default();
        let cover = world.surroundings.cover(point, false, &filter);
        let concealment = world.surroundings.concealment(&cover, self.here, point);
        self.optics.reach(concealment) < self.here.distance(point)
            || world.covered(self.here, point)
    }

    /// A probe that gets to scan around `point`: a basic one flies straight on, so it needs a
    /// clear way; a drone finds its own, but holds at its range. One at a time, and none while
    /// the last one's pings still track somebody.
    fn probe(&self, world: &ItemWorld, point: Vec2) -> Option<Launch> {
        let probe_config = &world.probe_config;
        let kind = self.first_of([ItemKind::BasicProbe, ItemKind::DroneProbe])?;
        let scanning = world
            .probes
            .iter()
            .any(|probe| probe.owner == self.ship && probe.kind.item() != ItemKind::Prospector);
        if scanning || !self.sight.tracks.is_empty() {
            return None;
        }
        let offset = point - self.here;
        let distance = offset.length();
        if kind == ItemKind::BasicProbe
            && world.clear_distance(self.here, offset, distance, None) >= distance
        {
            let aim = aim_against_drift(offset, self.velocity, probe_config.basic_launch_speed);
            return Some(Launch::along(ItemKind::BasicProbe, aim));
        }
        let holds_near = (probe_config.drone_range - distance).abs() <= probe_config.scan_range;
        (self.has(ItemKind::DroneProbe) && holds_near)
            .then(|| Launch::along(ItemKind::DroneProbe, offset))
    }

    /// Its prospector, to look for crystals where it is headed, one at a time. It takes the
    /// drone in again like any other thing it can use.
    fn prospect(&self, world: &ItemWorld) -> Option<Launch> {
        let is_out = world
            .probes
            .iter()
            .any(|probe| probe.owner == self.ship && probe.kind.item() == ItemKind::Prospector);
        // Launching one exposes it.
        (self.has(ItemKind::Prospector) && !is_out && self.unwatched(world))
            .then(|| Launch::along(ItemKind::Prospector, self.forward))
    }

    /// Where a machine of `kind` would stand if it used one now.
    fn machine_spot(&self, world: &ItemWorld, kind: MachineKind) -> Option<MachineSpot> {
        match kind {
            MachineKind::Rig(rig) => rig_spot(
                &world.machine_config,
                rig,
                &world.spatial,
                &world.rocks,
                self.ship,
                self.here,
                self.turret,
                self.hold,
                self.survey,
            )
            .ok(),
            MachineKind::CanisterDepot => world
                .depot_ground
                .spot(self.ship, self.here, self.turret, self.hold)
                .ok(),
            MachineKind::Sentry => sentry_spot(
                &world.sentry_config,
                &world.machine_config,
                &world.spatial,
                |entity| world.rocks.contains(entity),
                &world.zones,
                self.ship,
                self.here,
                self.turret,
                self.hold,
                *world.sentries_at_work.get(self.ship).ok()?,
            )
            .ok(),
            // Pilots don't use any.
            MachineKind::Synthesizer => None,
        }
    }

    /// The machine it carries on `rock`, near `surface` (in the rock's frame), once it aims there
    /// and there is room for it: a body it is set into or that flies into it, the pilot's own
    /// ship first of all, tears it off at once.
    fn machine(
        &self,
        world: &ItemWorld,
        kind: MachineKind,
        rock: Entity,
        surface: Vec2,
    ) -> Option<Launch> {
        /// How far (m) from the spot it chose is near enough.
        const NEAR_ENOUGH: f32 = 2.0;
        let body = world.machine_bodies.of(kind);
        let spot = self
            .machine_spot(world, kind)
            .filter(|spot| spot.rock == rock)?;
        let (position, rotation, _) = world.rocks.get(rock).ok()?;
        let chosen = position.0 + *rotation * surface;
        let pose = spot.standing_pose(body);
        let in_the_way = world.spatial.shape_intersections(
            &Collider::rectangle(body.half_size.x * 2.0, body.half_size.y * 2.0),
            pose.translation,
            pose.rotation.as_radians(),
            &SpatialQueryFilter::from_excluded_entities([rock]),
        );
        // Where it drifts to in the next second, before it has turned away.
        let drifts_into_it =
            (self.here + self.velocity).distance(pose.translation) < MACHINE_CLEARANCE;
        (spot.surface.distance(chosen) <= NEAR_ENOUGH && in_the_way.is_empty() && !drifts_into_it)
            .then(|| Launch::along(kind.item(), self.turret.direction()))
    }
}

/// Where to aim something that leaves the ship at `launch_speed` on top of the ship's
/// `velocity`, so it flies along `offset`.
fn aim_against_drift(offset: Vec2, velocity: Vec2, launch_speed: f32) -> Vec2 {
    let course = offset.normalize_or(Vec2::Y);
    let drift = velocity.reject_from_normalized(course) / launch_speed.max(1e-3);
    course * (1.0 - drift.length_squared()).max(0.0).sqrt() - drift
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_launch_aimed_against_the_drift_flies_along_its_course() {
        let (offset, velocity) = (Vec2::new(3.0, 20.0), Vec2::new(9.0, -4.0));
        let aim = aim_against_drift(offset, velocity, 30.0);
        assert!((aim.length() - 1.0).abs() < 1e-5);
        let flight = velocity + aim * 30.0;
        assert!(flight.angle_to(offset).abs() < 1e-4, "{flight}");
    }
}
