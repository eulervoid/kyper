//! Sentries: gun emplacements welded to rocks (PLAN §6.6).
//!
//! A sentry is a machine ([`crate::machine`]): the arena's stand on substance-rich rocks from the
//! start and fire at every ship, and ships set up their own from a kit ([`ItemKind::SentryKit`],
//! [`sentry_spot`]). Those fire at the Guards and at hazards on sight, but at another ship only
//! while it is hostile to their owner ([`HostileTo`], [`crate::grudge`]).
//!
//! Its searchlight sweeps back and forth across its field of fire. The searchlight is a real
//! [`LightSource`]: whatever it reaches is lit for every observer. The sentry sees ships by
//! the same rule as ships (PLAN §7.3). Once it sees one in range and in its field of fire,
//! it locks on: the searchlight follows the ship, and after a short delay it fires,
//! leading the target, with the ships' projectiles. When it loses sight of the ship, it
//! sweeps a narrow arc around where it expects the ship for a while, then resumes its
//! sweep. It does the same towards a noise in its field of fire whose source it can't see
//! (PLAN §7.5).
//!
//! It goes dead ([`MachineState::Loose`]) when it is shot down, when its rock breaks or when the
//! weld snaps (the beam pulls it off). A ship's breaks up when it is shot down, and goes dead
//! when its owner is destroyed or has left. Towing the rock moves it along, and it keeps firing, so players can
//! drag one into a rival's mining spot.

use std::f32::consts::TAU;

use avian2d::prelude::*;
use bevy::{
    ecs::{entity::MapEntities, system::SystemParam},
    prelude::*,
};
use rand::RngExt;
use serde::{Deserialize, Serialize};

use crate::asteroid::Asteroid;
use crate::breakup::Breakable;
use crate::canister::Canister;
use crate::concealment::Optics;
use crate::extraction_zone::{ExtractionZone, clear_of_zones, zone_at};
use crate::grappler::Grappler;
use crate::guards::{GuardProbe, GuardScout, GuardShip};
use crate::health::{Destroyed, Health};
use crate::hold::Hold;
use crate::input::{PreviousShipInput, ShipInput};
use crate::item::{ItemKind, pressed_item};
use crate::light::{LightConfig, LightSource, Sight};
use crate::machine::{
    Machine, MachineBody, MachineConfig, MachineKind, MachineSite, MachineSpot, MachineState,
    Owner, machine_bundle,
};
use crate::mine::{Mine, MineConfig, MineKind, Prey};
use crate::noise::Noises;
use crate::rng::SimRng;
use crate::scavenger::Nest;
use crate::seeker::Seeker;
use crate::ship::{Ship, ShipInactive, Turret};
use crate::slice::CrossSection;
use crate::substance::SubstanceDeposit;
use crate::transport::Transport;
use crate::tug::{Tug, TugKind};
use crate::weapon::{CannonConfig, spawn_projectile};
use crate::weld::WeldStrength;
use crate::{SimSet, SimTick, TICK_HZ, is_authoritative};

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct SentryConfig {
    /// At most this many of the arena's, on the richest rocks.
    pub count: usize,
    /// Its `light_radius` is the glow around the sentry, which keeps the sentry itself lit.
    pub body: MachineBody,
    /// The health of one a ship set, in place of `body`'s.
    pub kit_health: f32,
    /// How many of a ship's can be at work at once.
    pub kit_limit: u32,
    /// How long (ticks) a ship's stay hostile to another ship after the last thing it did to
    /// their owner ([`crate::grudge`]).
    pub grudge_ticks: u32,
    /// Reach (m) of the searchlight and the gun, and how far the sentry sees a ship in
    /// plain view (its `Optics`): it only
    /// locks onto ships within it.
    pub range: f32,
    /// Half opening angle (rad) of the searchlight cone.
    pub searchlight_half_angle: f32,
    /// How far (rad) the sentry turns either side of straight up from its rock.
    pub field_of_fire: f32,
    /// Turn rate (rad/s) while sweeping.
    pub sweep_rate: f32,
    /// Turn rate (rad/s) while following a target.
    pub track_rate: f32,
    /// How long (ticks) it searches for a target it lost before it sweeps again.
    pub search_ticks: u32,
    /// How far (rad) it sweeps either side of where it expects a lost target.
    pub search_arc: f32,
    /// Delay between locking on and the first shot (64 ticks = 1 s).
    pub lock_ticks: u32,
    pub cooldown_ticks: u32,
    /// It fires once its aim is this close (rad) to the lead.
    pub aim_tolerance: f32,
    /// Distance from the sentry centre where projectiles spawn.
    pub muzzle_offset: f32,
}

impl Default for SentryConfig {
    fn default() -> Self {
        Self {
            count: 6,
            body: MachineBody {
                half_size: Vec2::new(0.6, 0.5),
                density: 1000.0,
                max_health: 30.0,
                light_radius: 1.5,
                strength: WeldStrength {
                    break_force: 30_000.0,
                    break_ticks: 8,
                },
            },
            kit_health: 80.0,
            kit_limit: 3,
            grudge_ticks: 60 * TICK_HZ as u32,
            range: 32.0,
            searchlight_half_angle: 0.18,
            field_of_fire: 1.2,
            sweep_rate: 0.6,
            track_rate: 2.5,
            search_ticks: 192,
            search_arc: 0.25,
            lock_ticks: 48,
            cooldown_ticks: 32,
            aim_tolerance: 0.05,
            muzzle_offset: 1.0,
        }
    }
}

/// What makes a [`Machine`] a sentry: its searchlight and gun. They work as long as the machine
/// does.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[component(map_entities)]
#[require(Sight, HostileTo)]
pub struct Sentry {
    /// The angle (rad) of searchlight and gun from the sentry's `+Y` (away from its rock),
    /// within the field of fire.
    pub aim: f32,
    pub mode: SentryMode,
}

/// The `Name`s of the ships a ship's sentry fires at, for what they did to its owner
/// ([`crate::grudge`]). Everyone can tell. The arena's fire at every ship and leave this empty.
#[derive(Component, Reflect, Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
pub struct HostileTo(pub Vec<Name>);

/// On a ship: how many sentries it set are at work, wherever they are.
#[derive(
    Component, Reflect, Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize,
)]
#[reflect(Component)]
pub struct SentriesAtWork(pub u32);

/// Whether a sentry fires at the ship named `ship` when it sees it.
pub fn endangers(sentry: &Machine, hostile_to: &HostileTo, ship: &Name) -> bool {
    sentry.is_working()
        && match &sentry.owner {
            Owner::Arena => true,
            Owner::Ship(_) => hostile_to.0.contains(ship),
        }
}

#[derive(Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum SentryMode {
    /// No target: the searchlight sweeps towards one end of the field of fire.
    Sweeping { turning: Turning },
    /// Locked onto `target`; the next shot (the first one after the lock-on delay) at
    /// `next_shot_tick`.
    Tracking { target: Entity, next_shot_tick: u64 },
    /// Lost its target: the searchlight sweeps `search_arc` either side of `point`, where
    /// it expects the target, until `until_tick`.
    Searching {
        point: Vec2,
        until_tick: u64,
        turning: Turning,
    },
}

#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Turning {
    CounterClockwise,
    Clockwise,
}

impl MapEntities for Sentry {
    fn map_entities<M: EntityMapper>(&mut self, mapper: &mut M) {
        match &mut self.mode {
            SentryMode::Tracking { target, .. } => *target = mapper.get_mapped(*target),
            SentryMode::Sweeping { .. } | SentryMode::Searching { .. } => {}
        }
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<SentryConfig>()
        .register_type::<Sentry>()
        .register_type::<HostileTo>()
        .register_type::<SentriesAtWork>()
        .init_resource::<SentryConfig>()
        .add_observer(set_optics)
        .add_systems(
            FixedUpdate,
            (
                set_sentries
                    .in_set(SimSet::Control)
                    .after(crate::synthesizer::set_synthesizers)
                    .run_if(is_authoritative),
                (
                    choose_targets.run_if(is_authoritative),
                    aim_and_fire,
                    point_searchlights,
                )
                    .chain()
                    .in_set(SimSet::Hazards),
                shoot_down_sentries
                    .in_set(SimSet::Destruction)
                    .after(crate::depot::destroy_depots)
                    .run_if(is_authoritative),
                shut_down_orphans
                    .in_set(SimSet::Gameplay)
                    .before(crate::machine::release_machines)
                    .run_if(is_authoritative),
                count_sentries
                    .in_set(SimSet::Gameplay)
                    .after(crate::machine::release_machines)
                    .run_if(is_authoritative),
            ),
        );
}

fn set_optics(trigger: On<Add<Sentry>>, config: Res<SentryConfig>, mut commands: Commands) {
    commands.entity(trigger.entity).insert(Optics {
        range: config.range,
    });
}

/// Why using a sentry kit sets none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SentryRefusal {
    /// The hold has no kit.
    NoKit,
    /// The ship has as many at work as it may ([`SentryConfig::kit_limit`]).
    TooMany,
    /// No rock along the turret within reach.
    NoRockInReach,
    /// The rock there lies in an extraction zone.
    InExtractionZone,
    /// Its gun would reach into an extraction zone from there.
    ReachesExtractionZone,
}

/// Where a ship would set a sentry now, or why it can't. The authority sets it by this; a
/// client tells its player why a press did nothing.
#[allow(clippy::too_many_arguments)]
pub fn sentry_spot<'a>(
    config: &SentryConfig,
    machine_config: &MachineConfig,
    spatial: &SpatialQuery,
    is_rock: impl Fn(Entity) -> bool,
    zones: impl IntoIterator<Item = &'a ExtractionZone> + Clone,
    ship: Entity,
    position: Vec2,
    turret: &Turret,
    hold: &Hold,
    at_work: SentriesAtWork,
) -> Result<MachineSpot, SentryRefusal> {
    if hold.count(ItemKind::SentryKit) == 0 {
        return Err(SentryRefusal::NoKit);
    }
    if at_work.0 >= config.kit_limit {
        return Err(SentryRefusal::TooMany);
    }
    let spot = machine_config
        .rock_in_reach(spatial, ship, position, turret, is_rock)
        .ok_or(SentryRefusal::NoRockInReach)?;
    let stands_at = spot.standing_pose(&config.body).translation;
    if zone_at(zones.clone(), stands_at).is_some() {
        return Err(SentryRefusal::InExtractionZone);
    }
    if !clear_of_zones(zones, stands_at, config.range) {
        return Err(SentryRefusal::ReachesExtractionZone);
    }
    Ok(spot)
}

/// A press of the item button with a sentry kit sets it where the turret points
/// ([`sentry_spot`]); the kit leaves the hold.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn set_sentries(
    mut commands: Commands,
    config: Res<SentryConfig>,
    machine_config: Res<MachineConfig>,
    spatial: SpatialQuery,
    rocks: Query<(&Position, &Rotation), With<Asteroid>>,
    zones: Query<&ExtractionZone>,
    mut ships: Query<
        (
            Entity,
            &Name,
            &ShipInput,
            &PreviousShipInput,
            &Position,
            &Turret,
            &mut Hold,
            &SentriesAtWork,
        ),
        (With<Ship>, Without<ShipInactive>),
    >,
) {
    for (ship, name, input, previous, position, turret, mut hold, at_work) in &mut ships {
        if pressed_item(input, previous) != Some(ItemKind::SentryKit) {
            continue;
        }
        let Ok(spot) = sentry_spot(
            &config,
            &machine_config,
            &spatial,
            |entity| rocks.contains(entity),
            &zones,
            ship,
            position.0,
            turret,
            &hold,
            *at_work,
        ) else {
            continue;
        };
        let Ok((rock_position, rock_rotation)) = rocks.get(spot.rock) else {
            continue;
        };
        hold.remove_item(ItemKind::SentryKit);
        spawn_ship_sentry(
            &mut commands,
            &config,
            name.clone(),
            spot,
            Isometry2d::new(rock_position.0, Rot2::from(*rock_rotation)),
        );
    }
}

/// Sets a sentry of the ship named `owner` on `spot`, welded to its rock, which stands at
/// `rock_pose`.
pub fn spawn_ship_sentry(
    commands: &mut Commands,
    config: &SentryConfig,
    owner: Name,
    spot: MachineSpot,
    rock_pose: Isometry2d,
) -> Entity {
    commands
        .spawn((
            sentry_bundle(config, Owner::Ship(owner), spot, rock_pose),
            Breakable::Sentry,
        ))
        .insert(Health::new(config.kit_health))
        .id()
}

fn sentry_bundle(
    config: &SentryConfig,
    owner: Owner,
    spot: MachineSpot,
    rock_pose: Isometry2d,
) -> impl Bundle + use<> {
    (
        Name::new("Sentry"),
        Sentry {
            aim: 0.0,
            mode: SentryMode::Sweeping {
                turning: Turning::CounterClockwise,
            },
        },
        machine_bundle(
            MachineKind::Sentry,
            owner,
            &config.body,
            MachineSite::OnRock { spot, rock_pose },
        ),
    )
}

/// Spawns one of the arena's sentries welded onto `asteroid` (at `rock_position`, `rock_rotation`, with this
/// cross-section), where the surface faces `direction` (world space) from the rock's centre.
pub fn spawn_sentry(
    commands: &mut Commands,
    config: &SentryConfig,
    asteroid: Entity,
    rock_position: Vec2,
    rock_rotation: Rot2,
    rock: &CrossSection,
    direction: Vec2,
) -> Option<Entity> {
    let (surface, normal) = surface_towards(rock, rock_rotation.inverse() * direction)?;
    let spot = MachineSpot {
        rock: asteroid,
        surface: rock_position + rock_rotation * surface,
        normal: rock_rotation * normal,
    };
    let rock_pose = Isometry2d::new(rock_position, rock_rotation);
    Some(
        commands
            .spawn(sentry_bundle(config, Owner::Arena, spot, rock_pose))
            .id(),
    )
}

/// Sentries on the rocks with the most valuable deposits, at a random spot of each one's surface. Authoritative;
/// runs when a match starts, after the asteroid field exists.
pub(crate) fn place_sentries(
    mut commands: Commands,
    mut rng: ResMut<SimRng>,
    config: Res<SentryConfig>,
    asteroids: Query<(
        Entity,
        &Position,
        &Rotation,
        &CrossSection,
        &SubstanceDeposit,
    )>,
) {
    // The most valuable deposits first; equal ones by position, as a query's order differs
    // between runs (see `SimRng`).
    let mut rich: Vec<_> = asteroids.iter().collect();
    let worth = |deposit: &SubstanceDeposit| deposit.richness * deposit.kind.credits() as f32;
    rich.sort_by(|(_, a, .., a_deposit), (_, b, .., b_deposit)| {
        worth(b_deposit)
            .total_cmp(&worth(a_deposit))
            .then(a.x.total_cmp(&b.x))
            .then(a.y.total_cmp(&b.y))
    });
    for (asteroid, position, rotation, section, _) in rich.into_iter().take(config.count) {
        let direction = Vec2::from_angle(rng.random_range(0.0..TAU));
        spawn_sentry(
            &mut commands,
            &config,
            asteroid,
            position.0,
            Rot2::from(*rotation),
            section,
            direction,
        );
    }
}

/// Where a ray from the origin along `direction` last leaves the rock, and the outward
/// normal there.
fn surface_towards(rock: &CrossSection, direction: Vec2) -> Option<(Vec2, Vec2)> {
    let farthest = rock
        .surface()
        .iter()
        .filter_map(|&[start, end]| {
            let edge = end - start;
            let denominator = direction.perp_dot(edge);
            if denominator.abs() < 1e-6 {
                return None;
            }
            let along_ray = start.perp_dot(edge) / denominator;
            let along_edge = start.perp_dot(direction) / denominator;
            ((0.0..=1.0).contains(&along_edge) && along_ray > 0.0).then_some(along_ray)
        })
        .max_by(f32::total_cmp)?;
    rock.nearest_surface(direction * farthest)
}

/// Angle (rad) of `world_direction` from a sentry's `+Y`.
fn local_angle(rotation: &Rotation, world_direction: Vec2) -> f32 {
    Vec2::Y.angle_to(rotation.inverse() * world_direction)
}

/// World direction of a sentry's searchlight and gun.
fn aim_direction(rotation: &Rotation, aim: f32) -> Vec2 {
    *rotation * (Rot2::radians(aim) * Vec2::Y)
}

/// What sentries fire at.
#[derive(SystemParam)]
struct SentryTargets<'w, 's> {
    mine_config: Res<'w, MineConfig>,
    prey: Query<'w, 's, (), Prey>,
    #[allow(clippy::type_complexity)]
    ships: Query<'w, 's, (&'static Name, Has<GuardShip>), (With<Ship>, Without<ShipInactive>)>,
    #[allow(clippy::type_complexity)]
    drones: Query<
        'w,
        's,
        (),
        Or<(
            With<GuardScout>,
            With<GuardProbe>,
            With<Grappler>,
            With<Nest>,
        )>,
    >,
    tugs: Query<'w, 's, &'static Tug>,
    seekers: Query<'w, 's, &'static Seeker>,
    mines: Query<'w, 's, &'static MineKind, With<Mine>>,
    sentries: Query<'w, 's, &'static Machine, With<Sentry>>,
}

impl SentryTargets<'_, '_> {
    /// Whether a sentry of `owner` fires at `target`, `distance` (m) away, on sight.
    fn include(
        &self,
        owner: &Owner,
        hostile_to: &HostileTo,
        target: Entity,
        distance: f32,
    ) -> bool {
        match owner {
            Owner::Arena => self.prey.contains(target),
            Owner::Ship(_) => {
                self.drones.contains(target)
                    || self
                        .ships
                        .get(target)
                        .is_ok_and(|(name, is_guard)| is_guard || hostile_to.0.contains(name))
                    || self.is_live_hazard(target, distance)
            }
        }
    }

    /// Whether `target` is a hazard of the arena that is still a threat. Not a mine whose blast
    /// would reach the sentry itself, nor one that a ship dropped.
    fn is_live_hazard(&self, target: Entity, distance: f32) -> bool {
        let scavenger = self.tugs.get(target).is_ok_and(|tug| match tug.kind {
            TugKind::Scavenger => true,
            TugKind::MachineCollector { .. } | TugKind::ShipCollector { .. } => false,
        });
        let seeker = self.seekers.get(target).is_ok_and(|seeker| match seeker {
            Seeker::Drifting { .. } | Seeker::Hunting { .. } | Seeker::Searching { .. } => true,
            Seeker::Spent => false,
        });
        let mine = self.mines.get(target).is_ok_and(|kind| match kind {
            MineKind::Field => distance > self.mine_config.blast.radius + 1.0,
            MineKind::Dropped | MineKind::Emp => false,
        });
        let sentry = self
            .sentries
            .get(target)
            .is_ok_and(|sentry| sentry.owner == Owner::Arena && sentry.is_working());
        scavenger || seeker || mine || sentry
    }
}

/// Sentries keep a target they still see in range and in their field of fire, otherwise
/// lock onto the nearest such target ([`SentryTargets`]). One that sees none searches where it
/// lost its target, or where it hears a noise in its field of fire that it can't see the source
/// of (PLAN §7.5); a ship's listens only to those it would fire at. Reads last tick's `Sight`.
/// Authoritative; clients get the choice through replication.
fn choose_targets(
    tick: Res<SimTick>,
    config: Res<SentryConfig>,
    light_config: Res<LightConfig>,
    noises: Res<Noises>,
    mut sentries: Query<(
        Entity,
        &mut Sentry,
        &Machine,
        &HostileTo,
        &Position,
        &Rotation,
        &Sight,
    )>,
    positions: Query<&Position>,
    targets: SentryTargets,
) {
    for (entity, mut sentry, machine, hostile_to, position, rotation, sight) in &mut sentries {
        if !machine.is_working() {
            continue;
        }
        let distance_if_in_reach = |target: Entity| {
            let offset = positions.get(target).ok()?.0 - position.0;
            let distance = offset.length();
            let in_reach = distance <= config.range
                && local_angle(rotation, offset).abs() <= config.field_of_fire
                && sight.visible.contains(&target)
                && targets.include(&machine.owner, hostile_to, target, distance);
            in_reach.then_some(distance)
        };
        if let SentryMode::Tracking { target, .. } = sentry.mode
            && distance_if_in_reach(target).is_some()
        {
            continue;
        }
        let nearest = sight
            .visible
            .iter()
            .filter_map(|&target| Some((target, distance_if_in_reach(target)?)))
            .min_by(|a, b| a.1.total_cmp(&b.1));
        let listens_to = |source: Entity| match machine.owner {
            Owner::Arena => true,
            Owner::Ship(_) => targets.include(&machine.owner, hostile_to, source, config.range),
        };
        // It can only turn to noises in its field of fire.
        let heard = noises
            .heard_where(
                entity,
                position.0,
                sight,
                tick.0.saturating_sub(1)..tick.0,
                listens_to,
            )
            .filter(|noise| {
                local_angle(rotation, noise.position - position.0).abs() <= config.field_of_fire
            })
            .map(|noise| SentryMode::Searching {
                point: noise.position,
                until_tick: tick.0 + config.search_ticks as u64,
                turning: Turning::CounterClockwise,
            });
        sentry.mode = match (nearest, sentry.mode) {
            (Some((target, _)), _) => SentryMode::Tracking {
                target,
                next_shot_tick: tick.0 + config.lock_ticks as u64,
            },
            (None, SentryMode::Tracking { target, .. }) => match sight.contact(target) {
                Some(contact) => SentryMode::Searching {
                    point: contact.search_point(&light_config),
                    until_tick: tick.0 + config.search_ticks as u64,
                    turning: Turning::CounterClockwise,
                },
                None => heard.unwrap_or(SentryMode::Sweeping {
                    turning: Turning::CounterClockwise,
                }),
            },
            (None, SentryMode::Sweeping { .. } | SentryMode::Searching { .. }) => match heard {
                Some(search) => search,
                None => continue,
            },
        };
    }
}

/// What a ship's sentry doesn't shoot through to get at its target.
type Bystander = Or<(
    With<Ship>,
    With<Machine>,
    With<Tug>,
    With<Canister>,
    With<Transport>,
)>;

/// Sweep, search, or follow the target's lead and fire once on it; a ship's holds its fire
/// while someone else is in the way. Runs on every role, like the ships' guns, so clients
/// predict the shots.
#[allow(clippy::too_many_arguments)]
fn aim_and_fire(
    mut commands: Commands,
    tick: Res<SimTick>,
    time: Res<Time>,
    config: Res<SentryConfig>,
    weapon: Res<CannonConfig>,
    spatial: SpatialQuery,
    mut sentries: Query<(
        Entity,
        &mut Sentry,
        &Machine,
        &Position,
        &Rotation,
        &LinearVelocity,
    )>,
    targets: Query<(&Position, &LinearVelocity), Without<ShipInactive>>,
    bystanders: Query<(), Bystander>,
) {
    let dt = time.delta_secs();
    for (entity, mut sentry, machine, position, rotation, velocity) in &mut sentries {
        if !machine.is_working() {
            continue;
        }
        let Sentry { aim, mode } = &mut *sentry;
        match mode {
            SentryMode::Sweeping { turning } => {
                sweep(
                    aim,
                    turning,
                    -config.field_of_fire,
                    config.field_of_fire,
                    config.sweep_rate * dt,
                );
            }
            SentryMode::Searching {
                until_tick,
                turning,
                ..
            } if tick.0 >= *until_tick => {
                *mode = SentryMode::Sweeping { turning: *turning };
            }
            SentryMode::Searching { point, turning, .. } => {
                let fof = config.field_of_fire;
                let centre = local_angle(rotation, *point - position.0).clamp(-fof, fof);
                let (from, to) = (
                    (centre - config.search_arc).max(-fof),
                    (centre + config.search_arc).min(fof),
                );
                sweep(aim, turning, from, to, config.sweep_rate * dt);
            }
            SentryMode::Tracking {
                target,
                next_shot_tick,
            } => {
                let Ok((target_position, target_velocity)) = targets.get(*target) else {
                    continue;
                };
                let offset = target_position.0 - position.0;
                // Shots inherit the sentry's velocity, so lead in its frame.
                let lead =
                    lead_direction(offset, target_velocity.0 - velocity.0, weapon.muzzle_speed);
                let wanted =
                    local_angle(rotation, lead).clamp(-config.field_of_fire, config.field_of_fire);
                *aim = turn_towards(*aim, wanted, config.track_rate * dt);
                if tick.0 < *next_shot_tick || (wanted - *aim).abs() > config.aim_tolerance {
                    continue;
                }
                let barrel = aim_direction(rotation, *aim);
                let in_the_way = || {
                    let filter = SpatialQueryFilter::from_excluded_entities([entity]);
                    let direction = Dir2::new(barrel).ok()?;
                    spatial
                        .cast_ray(position.0, direction, offset.length(), true, &filter)
                        .map(|hit| hit.entity)
                        .filter(|hit| *hit != *target && bystanders.contains(*hit))
                };
                let holds_fire = match machine.owner {
                    Owner::Arena => false,
                    Owner::Ship(_) => in_the_way().is_some(),
                };
                if holds_fire {
                    continue;
                }
                *next_shot_tick = tick.0 + config.cooldown_ticks as u64;
                let muzzle = position.0 + barrel * config.muzzle_offset;
                let shot_velocity = velocity.0 + barrel * weapon.muzzle_speed;
                spawn_projectile(
                    &mut commands,
                    weapon.bolt(entity, *tick),
                    muzzle,
                    shot_velocity,
                );
            }
        }
    }
}

/// `aim` turned by at most `max_step` towards the end of `from..=to` it is `turning`
/// towards, turning back once there.
fn sweep(aim: &mut f32, turning: &mut Turning, from: f32, to: f32, max_step: f32) {
    let end = match turning {
        Turning::CounterClockwise => to,
        Turning::Clockwise => from,
    };
    *aim = turn_towards(*aim, end, max_step);
    if *aim == end {
        *turning = match turning {
            Turning::CounterClockwise => Turning::Clockwise,
            Turning::Clockwise => Turning::CounterClockwise,
        };
    }
}

/// `from` turned towards `to` by at most `max_step`.
fn turn_towards(from: f32, to: f32, max_step: f32) -> f32 {
    from + (to - from).clamp(-max_step, max_step)
}

/// Direction to fire a shot at `speed` so it meets a target at `offset` moving at
/// `velocity` (both relative to the shooter). Straight at the target if the shot can't
/// catch it.
fn lead_direction(offset: Vec2, velocity: Vec2, speed: f32) -> Vec2 {
    // Solve |offset + velocity t| = speed t for the earliest t > 0.
    let a = velocity.length_squared() - speed * speed;
    let b = 2.0 * offset.dot(velocity);
    let c = offset.length_squared();
    let time = if a.abs() < 1e-6 {
        (b < 0.0).then_some(-c / b)
    } else {
        let discriminant = b * b - 4.0 * a * c;
        (discriminant >= 0.0)
            .then(|| {
                let root = discriminant.sqrt();
                [(-b - root) / (2.0 * a), (-b + root) / (2.0 * a)]
                    .into_iter()
                    .filter(|&t| t > 0.0)
                    .min_by(f32::total_cmp)
            })
            .flatten()
    };
    let meeting_point = offset + velocity * time.unwrap_or(0.0);
    meeting_point.try_normalize().unwrap_or(Vec2::Y)
}

/// Working sentries carry their searchlight as a [`LightSource`].
pub(crate) fn point_searchlights(
    mut commands: Commands,
    config: Res<SentryConfig>,
    mut sentries: Query<(
        Entity,
        &Sentry,
        &Machine,
        &Rotation,
        Option<&mut LightSource>,
    )>,
) {
    for (entity, sentry, machine, rotation, light) in &mut sentries {
        if !machine.is_working() {
            if light.is_some() {
                commands.entity(entity).remove::<LightSource>();
            }
            continue;
        }
        let wanted = LightSource {
            pool_radius: config.body.light_radius,
            cone_direction: aim_direction(rotation, sentry.aim),
            cone_range: config.range,
            cone_half_angle: config.searchlight_half_angle,
        };
        match light {
            Some(mut light) => {
                light.set_if_neq(wanted);
            }
            None => {
                commands.entity(entity).insert(wanted);
            }
        }
    }
}

/// The arena's sentries go dead when they are shot down, and drop off their rock. A ship's
/// breaks up ([`Breakable::Sentry`]): nobody packs up a whole one out of its wreck.
pub(crate) fn shoot_down_sentries(
    mut commands: Commands,
    mut destroyed: MessageReader<Destroyed>,
    mut sentries: Query<&mut Machine, With<Sentry>>,
) {
    for event in destroyed.read() {
        let Ok(mut machine) = sentries.get_mut(event.entity) else {
            continue;
        };
        match machine.owner {
            Owner::Arena => machine.state = MachineState::Loose,
            Owner::Ship(_) => commands.entity(event.entity).despawn(),
        }
    }
}

/// A ship's sentries go dead once it is destroyed or has left the match, for good.
fn shut_down_orphans(
    ships: Query<(&Name, Option<&ShipInactive>), With<Ship>>,
    mut sentries: Query<&mut Machine, With<Sentry>>,
) {
    let is_here = |owner: &Name| {
        ships.iter().any(|(name, inactive)| {
            name == owner
                && match inactive {
                    None | Some(ShipInactive::Aboard) => true,
                    Some(ShipInactive::Destroyed { .. } | ShipInactive::Extracted { .. }) => false,
                }
        })
    };
    for mut machine in &mut sentries {
        let orphaned =
            machine.is_working() && machine.owner.ship().is_some_and(|owner| !is_here(owner));
        if orphaned {
            machine.state = MachineState::Loose;
        }
    }
}

fn count_sentries(
    sentries: Query<&Machine, With<Sentry>>,
    mut ships: Query<(&Name, &mut SentriesAtWork), With<Ship>>,
) {
    for (name, mut at_work) in &mut ships {
        let count = sentries
            .iter()
            .filter(|sentry| sentry.is_working() && sentry.owner.is(name))
            .count();
        at_work.set_if_neq(SentriesAtWork(count as u32));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lead_meets_a_crossing_target() {
        let offset = Vec2::new(0.0, 30.0);
        let velocity = Vec2::new(10.0, 0.0);
        let direction = lead_direction(offset, velocity, 60.0);
        // Shot and target arrive at the same point at the same time.
        let time = 30.0 / (direction.y * 60.0);
        let shot = direction * 60.0 * time;
        assert!(
            shot.distance(offset + velocity * time) < 1e-3,
            "{shot} vs {}",
            offset + velocity * time
        );
    }

    #[test]
    fn surface_of_a_square() {
        let square = [
            Vec2::new(-1.0, -1.0),
            Vec2::new(1.0, -1.0),
            Vec2::new(1.0, 1.0),
            Vec2::new(-1.0, 1.0),
        ];
        let (point, normal) = surface_towards(&CrossSection::convex(&square), Vec2::X).unwrap();
        assert!(
            point.distance(Vec2::X) < 1e-5 && normal.distance(Vec2::X) < 1e-5,
            "{point} {normal}"
        );
    }
}
