//! What the tests share: apps to test in, things to put into them, and ways to press buttons and
//! read off what happened. A helper that only one module needs stays there.

use std::time::Duration;

use bevy::prelude::*;
use bevy::time::TimeUpdateStrategy;
use kyper_sim::arena::ArenaConfig;
use kyper_sim::fitting::{Bow, Core, Engine, Jets, Segment, Spine, Stern};
use kyper_sim::health::DamageKind;
use kyper_sim::prelude::*;
use kyper_sim::salvage::Stowage;

// --- The app ---

/// App whose match starts with the next update: no AI, a fixed seed.
pub fn headless_app() -> App {
    match_app(MatchSettings {
        ai_count: 0,
        seed: Some(0x6b_7970_6572),
        ..default()
    })
}

pub fn match_app(settings: MatchSettings) -> App {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, TransformPlugin, SimPlugin::default()))
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
            1.0 / kyper_sim::TICK_HZ,
        )))
        .insert_resource(settings)
        // The scenes the tests build need the arena's middle clear.
        .insert_resource(MegastructureConfig {
            layout: MegastructureLayout::Absent,
        })
        // And no Guards coming in, unless a test wants them.
        .insert_resource(GuardConfig {
            schedule: GuardSchedule::Absent,
            ..default()
        });
    app.finish();
    app.cleanup();
    run_on_one_thread(&mut app);
    start_match(&mut app);
    app
}

/// A network client's sim without the netcode: its match runs on an empty field (the
/// server spawns the world), and the test drives the tick. Its ships are the player's own, so
/// they get a hold as from the server.
pub fn client_app() -> App {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        TransformPlugin,
        SimPlugin {
            role: SimRole::Client,
        },
    ))
    .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
        1.0 / kyper_sim::TICK_HZ,
    )))
    .add_systems(FixedFirst, |mut tick: ResMut<SimTick>| tick.0 += 1)
    .add_observer(|added: On<Add<Ship>>, mut commands: Commands| {
        commands
            .entity(added.entity)
            .insert_if_new(Hold::with_capacity(480_000));
    });
    app.finish();
    app.cleanup();
    run_on_one_thread(&mut app);
    start_match(&mut app);
    app.update();
    app
}

/// A match without AI whose Guards come in by `schedule`.
pub fn guard_match_app(schedule: GuardSchedule, secs: u64) -> App {
    let mut app = match_app(MatchSettings {
        ai_count: 0,
        duration: Duration::from_secs(secs),
        seed: Some(0x6b_7970_6572),
        ..default()
    });
    app.world_mut().resource_mut::<GuardConfig>().schedule = schedule;
    app
}

/// App whose arena has nothing in it, for controlled scenarios.
pub fn empty_app() -> App {
    use kyper_sim::asteroid::AsteroidFieldConfig;
    let mut app = headless_app();
    let world = app.world_mut();
    world.resource_mut::<AsteroidFieldConfig>().count = 0;
    world.resource_mut::<MineConfig>().count = 0;
    world.resource_mut::<SeekerConfig>().count = 0;
    world.resource_mut::<SentryConfig>().count = 0;
    world.resource_mut::<GrapplerConfig>().count = 0;
    world.resource_mut::<ScavengerConfig>().nest_count = 0;
    world.resource_mut::<ExtractionZoneConfig>().count = 0;
    let mut salvage = world.resource_mut::<SalvageConfig>();
    (salvage.wreck_count, salvage.satellite_count) = (0, 0);
    let mut fog = world.resource_mut::<FogConfig>();
    (fog.min_clouds, fog.max_clouds) = (0, 0);
    app.update(); // starts the match

    // Zones and clouds have no `Position`, but like all of a match they go when it ends.
    type OfTheMatch = Or<(
        With<avian2d::prelude::Position>,
        With<DespawnOnExit<MatchState>>,
    )>;
    let world = app.world_mut();
    let left: Vec<String> = world
        .query_filtered::<NameOrEntity, OfTheMatch>()
        .iter(world)
        .map(|thing| thing.to_string())
        .collect();
    assert!(left.is_empty(), "set the count of these to 0: {left:?}");

    // So a change to how the match starts doesn't change the rolls in every scenario.
    app.insert_resource(SimRng::from_seed(1));
    app
}

/// Small arena (100 m square) so transports reach the edge quickly, and a short telegraph.
pub fn small_arena_app() -> App {
    let mut app = empty_app();
    shrink_arena(&mut app, 2);
    app
}

/// Makes the arena `cells` cells wide and high, and transports warp in sooner: a pilot gets out
/// in a fraction of the usual time.
pub fn shrink_arena(app: &mut App, cells: u8) {
    let mut arena = app.world_mut().resource_mut::<ArenaConfig>();
    (arena.columns, arena.rows) = (cells, cells);
    app.world_mut()
        .resource_mut::<TransportConfig>()
        .telegraph_ticks = 128;
}

pub fn start_match(app: &mut App) {
    app.world_mut()
        .resource_mut::<NextState<MatchState>>()
        .set(MatchState::Running);
}

/// Many tests run at once, and an app is too small to gain from more threads of its own.
pub fn run_on_one_thread(app: &mut App) {
    for (_, schedule) in app.world_mut().resource_mut::<Schedules>().iter_mut() {
        schedule.set_executor(bevy::ecs::schedule::SingleThreadedExecutor::new());
    }
}

pub fn match_state(app: &App) -> MatchState {
    *app.world().resource::<State<MatchState>>().get()
}

/// Positions of every ship and asteroid, in a stable order.
pub fn world_snapshot(app: &mut App) -> Vec<(bool, Vec2)> {
    let mut q = app
        .world_mut()
        .query::<(&Transform, Has<Ship>, Has<Asteroid>)>();
    let mut bodies: Vec<_> = q
        .iter(app.world())
        .filter(|(_, ship, asteroid)| *ship || *asteroid)
        .map(|(tf, ship, _)| (ship, tf.translation.truncate()))
        .collect();
    bodies.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.x.total_cmp(&b.1.x)));
    bodies
}

/// Sets the match to end `secs` from now.
pub fn end_match_in(app: &mut App, secs: u64) {
    end_match_in_ticks(app, secs * 64);
}

/// Sets the match's length so that its time is up `ticks` from now.
pub fn end_match_in_ticks(app: &mut App, ticks: u64) {
    let end_tick = tick(app) + ticks;
    let mut running = app.world_mut().resource_mut::<RunningMatch>();
    running.length_ticks = end_tick - running.start_tick;
}

/// Runs `scene` for several seeds at once, to reseed `SimRng` with: for what pilots do, whatever
/// their dice say. A panic names its seed, as the thread's name.
pub fn on_several_seeds<T: Send>(scene: impl Fn(u64) -> T + Sync) -> Vec<T> {
    std::thread::scope(|scope| {
        let runs: Vec<_> = (1..=8)
            .map(|seed| {
                let scene = &scene;
                std::thread::Builder::new()
                    .name(format!("seed {seed}"))
                    .spawn_scoped(scope, move || scene(seed))
                    .unwrap()
            })
            .collect();
        runs.into_iter().map(|run| run.join().unwrap()).collect()
    })
}

// --- Running it ---

pub fn run_ticks(app: &mut App, ticks: u32) {
    for _ in 0..ticks {
        app.update();
    }
}

/// Runs until `done`, which has to come true within `max_ticks`.
#[track_caller]
pub fn run_until(app: &mut App, max_ticks: u32, done: impl FnMut(&mut App) -> bool) {
    assert!(
        happens_within(app, max_ticks, done),
        "not done within {max_ticks} ticks"
    );
}

/// Runs for `ticks`, or until `happens` comes true; whether it did. For what may not happen;
/// what has to is for [`run_until`].
#[must_use]
pub fn happens_within(
    app: &mut App,
    ticks: u32,
    mut happens: impl FnMut(&mut App) -> bool,
) -> bool {
    (0..ticks).any(|_| {
        app.update();
        happens(app)
    })
}

/// A server or a fast client runs several frames per tick, and most frames have none.
pub fn run_frames_per_tick(app: &mut App, frames: u32) {
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
        1.0 / (kyper_sim::TICK_HZ * f64::from(frames)),
    )));
}

/// Lets the shadows fall before a pilot spawned next looks around.
pub fn settle(app: &mut App) {
    app.update();
    app.update();
}

pub fn tick(app: &App) -> u64 {
    app.world().resource::<SimTick>().0
}

// --- Any entity ---

/// Spawns one kind of thing at a position, for tests over several kinds.
pub type SpawnAt = fn(&mut App, Vec2) -> Entity;

pub fn count<T: Component>(app: &mut App) -> usize {
    app.world_mut().query::<&T>().iter(app.world()).count()
}

/// The one entity there is with `C`.
pub fn only<C: Component>(app: &mut App) -> Entity {
    let world = app.world_mut();
    world
        .query_filtered::<Entity, With<C>>()
        .single(world)
        .expect("one of them")
}

/// Puts `entity` at `to`, without running a tick.
pub fn place(app: &mut App, entity: Entity, to: Vec2) {
    use avian2d::prelude::Position;
    app.world_mut()
        .entity_mut(entity)
        .insert((Position(to), Transform::from_translation(to.extend(0.0))));
}

/// [`place`]s `entity` and runs the two ticks until everything has noticed.
pub fn teleport(app: &mut App, entity: Entity, to: Vec2) {
    place(app, entity, to);
    app.update();
    app.update();
}

pub fn pos(app: &App, e: Entity) -> Vec2 {
    app.world()
        .get::<Transform>(e)
        .unwrap()
        .translation
        .truncate()
}

pub fn heading(app: &App, ship: Entity) -> Vec2 {
    (app.world().get::<Transform>(ship).unwrap().rotation * Vec3::Y).truncate()
}

pub fn set_velocity(app: &mut App, entity: Entity, velocity: Vec2) {
    app.world_mut()
        .entity_mut(entity)
        .insert(avian2d::prelude::LinearVelocity(velocity));
}

pub fn velocity(app: &App, entity: Entity) -> Vec2 {
    app.world()
        .get::<avian2d::prelude::LinearVelocity>(entity)
        .unwrap()
        .0
}

pub fn speed(app: &App, ship: Entity) -> f32 {
    velocity(app, ship).length()
}

pub fn mass(app: &App, entity: Entity) -> f32 {
    app.world()
        .get::<avian2d::prelude::ComputedMass>(entity)
        .unwrap()
        .value()
}

pub fn body_velocity(app: &App, body: Entity) -> (Vec2, f32) {
    use avian2d::prelude::{AngularVelocity, LinearVelocity};
    (
        app.world().get::<LinearVelocity>(body).unwrap().0,
        app.world().get::<AngularVelocity>(body).unwrap().0,
    )
}

/// The velocity of the common centre of mass of `ship` and `rock`.
pub fn common_velocity(app: &App, ship: Entity, rock: Entity) -> Vec2 {
    let (ship_mass, rock_mass) = (mass(app, ship), mass(app, rock));
    (body_velocity(app, ship).0 * ship_mass + body_velocity(app, rock).0 * rock_mass)
        / (ship_mass + rock_mass)
}

pub fn assert_near(actual: f32, expected: f32, what: &str) {
    assert!(
        (actual - expected).abs() < 0.05 * expected,
        "{what}: {actual}, expected about {expected}"
    );
}

// --- Ships ---

pub fn spawn_test_ship(app: &mut App, position: Vec2) -> Entity {
    let config = app.world().resource::<ShipConfig>().clone();
    let ship = {
        let mut commands = app.world_mut().commands();
        spawn_ship(&mut commands, &config, position)
    };
    app.world_mut().flush();
    ship
}

pub fn spawn_test_ship_of(app: &mut App, fitting: Fitting, position: Vec2) -> Entity {
    let ship = spawn_test_ship(app, position);
    app.world_mut().entity_mut(ship).insert(fitting);
    app.world_mut().flush();
    ship
}

pub fn spawn_named_ship(app: &mut App, name: &'static str, position: Vec2) -> Entity {
    let ship = spawn_test_ship(app, position);
    app.world_mut().entity_mut(ship).insert(Name::new(name));
    ship
}

/// A player's ship far off, so that the match goes on once the others are out.
pub fn spawn_bystander(app: &mut App) -> Entity {
    spawn_test_ship(app, Vec2::new(-180.0, 180.0))
}

pub fn fitting(fore: Vec<Segment>, aft: Vec<Segment>, stern: Option<Engine>) -> Fitting {
    Fitting::new(Spine {
        bow: Bow::Basic,
        bow_jets: Jets::Basic,
        fore,
        core: Core::Basic,
        aft,
        stern: Stern {
            engine: stern,
            jets: Jets::Basic,
        },
    })
    .unwrap()
}

/// Long and slim: about 8 × 1.5 m.
pub fn long_fitting() -> Fitting {
    let frames = || vec![Segment::frame(None), Segment::frame(None)];
    fitting(frames(), frames(), Some(Engine::Large))
}

/// The medium stock fitting with `bow`.
pub fn medium_with(bow: Bow) -> Fitting {
    Fitting::new(Spine {
        bow,
        ..Fitting::default().spine().clone()
    })
    .unwrap()
}

/// Fits `ship` with `kind`.
pub fn fit_weapon(app: &mut App, ship: Entity, kind: WeaponKind) {
    app.world_mut().get_mut::<Weapons>(ship).unwrap().fit(kind);
}

pub fn active_weapon(app: &App, ship: Entity) -> WeaponKind {
    app.world().get::<Weapons>(ship).unwrap().active().kind()
}

pub fn spare_weapons(app: &App, ship: Entity) -> Vec<WeaponKind> {
    app.world().get::<Hold>(ship).unwrap().weapons().to_vec()
}

pub fn press(app: &mut App, ship: Entity, input: ShipInput) {
    app.world_mut().entity_mut(ship).insert(input);
    app.update();
    app.world_mut()
        .entity_mut(ship)
        .insert(ShipInput::default());
}

pub fn steer(app: &mut App, ship: Entity, steering: Steering) {
    app.world_mut().entity_mut(ship).insert(ShipInput {
        steering,
        ..default()
    });
}

pub fn controls(app: &App, ship: Entity) -> ShipControls {
    *app.world().get::<ShipControls>(ship).unwrap()
}

/// How far (m) `ship`'s hull is from `obstacle`.
pub fn hull_gap(app: &App, ship: Entity, obstacle: Entity) -> f32 {
    use avian2d::collision::collider::contact_query::distance;
    use avian2d::prelude::{Collider, Position, Rotation};
    let pose = |entity: Entity| {
        let entity = app.world().entity(entity);
        (
            entity.get::<Collider>().unwrap(),
            entity.get::<Position>().unwrap().0,
            *entity.get::<Rotation>().unwrap(),
        )
    };
    let (a, a_position, a_rotation) = pose(ship);
    let (b, b_position, b_rotation) = pose(obstacle);
    distance(a, a_position, a_rotation, b, b_position, b_rotation).unwrap()
}

/// Runs for `ticks` and returns the smallest gap between `ship` and `obstacle` on the way.
pub fn closest_gap(app: &mut App, ship: Entity, obstacle: Entity, ticks: u32) -> f32 {
    let mut closest = f32::INFINITY;
    for _ in 0..ticks {
        app.update();
        closest = closest.min(hull_gap(app, ship, obstacle));
    }
    closest
}

pub fn mounts(app: &App, ship: Entity) -> CanisterMounts {
    app.world().get::<CanisterMounts>(ship).unwrap().clone()
}

/// A world-space point on the flank `ship`'s `mount` hangs on.
pub fn mount_flank(app: &App, ship: Entity, mount: usize) -> Vec2 {
    let stats = app.world().get::<ShipStats>(ship).unwrap();
    let transform = app.world().get::<Transform>(ship).unwrap();
    transform
        .transform_point(stats.canister_mounts[mount].flank.extend(0.0))
        .truncate()
}

// --- Damage and how ships end ---

pub fn hit(app: &mut App, target: Entity, amount: f32) {
    hit_at(app, target, amount, Vec2::ZERO);
}

pub fn hit_at(app: &mut App, target: Entity, amount: f32, point: Vec2) {
    app.world_mut().write_message(kyper_sim::health::Damage {
        target,
        amount,
        point,
        direction: Vec2::X,
        area: HitArea::Point,
        source: None,
        kind: DamageKind::Force,
    });
}

/// Hits `rock` on its underside.
pub fn hit_surface(app: &mut App, rock: Entity, damage: f32) {
    let rotation = *app.world().get::<avian2d::prelude::Rotation>(rock).unwrap();
    let section = app.world().get::<CrossSection>(rock).unwrap();
    let below = rotation.inverse() * (Vec2::NEG_Y * 100.0);
    let (surface, _) = section.nearest_surface(below).unwrap();
    let point = pos(app, rock) + rotation * surface;
    hit_at(app, rock, damage, point);
}

pub fn health(app: &App, entity: Entity) -> f32 {
    app.world().get::<Health>(entity).unwrap().current
}

pub fn shield(app: &App, ship: Entity) -> f32 {
    app.world().get::<Shield>(ship).unwrap().charge
}

/// How much damage `ship`'s main parts take in all.
pub fn main_strength(app: &App, ship: Entity) -> f32 {
    app.world().get::<ShipStats>(ship).unwrap().main_strength
}

/// `Damage` messages from impacts, collected right after the physics step.
#[derive(Resource, Default)]
pub struct ImpactLog(pub Vec<kyper_sim::health::Damage>);

pub fn log_impacts(app: &mut App) {
    use avian2d::prelude::PhysicsSystems;
    app.init_resource::<ImpactLog>().add_systems(
        FixedPostUpdate,
        (|mut hits: MessageReader<kyper_sim::health::Damage>, mut log: ResMut<ImpactLog>| {
            log.0.extend(hits.read().copied());
        })
        .after(PhysicsSystems::Last),
    );
}

pub fn impacts_on(app: &App, target: Entity) -> Vec<kyper_sim::health::Damage> {
    app.world()
        .resource::<ImpactLog>()
        .0
        .iter()
        .filter(|hit| hit.target == target)
        .copied()
        .collect()
}

/// The surfaces of the `ProjectileHit`s on `target` so far, oldest first.
pub fn hit_surfaces(app: &mut App, target: Entity) -> Vec<HitSurface> {
    let mut hits = app.world_mut().query::<(Entity, &ProjectileHit)>();
    let mut hits: Vec<_> = hits
        .iter(app.world())
        .filter(|(_, hit)| hit.target == target)
        .map(|(entity, hit)| (entity, hit.surface))
        .collect();
    hits.sort_by_key(|(entity, _)| *entity);
    hits.into_iter().map(|(_, surface)| surface).collect()
}

/// The break-ups there are, oldest first.
pub fn breakups(app: &mut App) -> Vec<(Breakup, Vec2)> {
    let world = app.world_mut();
    let mut found: Vec<_> = world
        .query::<(Entity, &Breakup, &avian2d::prelude::Position)>()
        .iter(world)
        .map(|(entity, breakup, position)| (entity, *breakup, position.0))
        .collect();
    found.sort_by_key(|(entity, ..)| *entity);
    found
        .into_iter()
        .map(|(_, breakup, at)| (breakup, at))
        .collect()
}

pub fn part_conditions(app: &App, ship: Entity, wanted: impl Fn(Module) -> bool) -> Vec<Health> {
    let stats = app.world().get::<ShipStats>(ship).unwrap();
    let conditions = app.world().get::<PartConditions>(ship).unwrap();
    stats
        .breakable_parts
        .iter()
        .zip(conditions.iter())
        .filter(|(part, _)| wanted(part.module))
        .map(|(_, &condition)| condition)
        .collect()
}

/// Hits each part of `ship` that `wanted` picks, past its shield, with `share` of what
/// breaks it.
pub fn damage_parts(app: &mut App, ship: Entity, share: f32, wanted: impl Fn(Module) -> bool) {
    use avian2d::prelude::{Position, Rotation};
    app.world_mut().get_mut::<Shield>(ship).unwrap().charge = 0.0;
    let position = app.world().get::<Position>(ship).unwrap().0;
    let rotation = *app.world().get::<Rotation>(ship).unwrap();
    let parts = app.world().get::<ShipStats>(ship).unwrap();
    for part in parts.breakable_parts.clone() {
        if !wanted(part.module) {
            continue;
        }
        app.world_mut().write_message(kyper_sim::health::Damage {
            target: ship,
            amount: part.strength * share,
            point: position + rotation * part.centre,
            direction: Vec2::ZERO,
            area: HitArea::Point,
            source: None,
            kind: DamageKind::Force,
        });
    }
    app.update();
    app.update();
}

/// A `share` (%) of a part.
pub fn damaged_part(module: Module, percent: u8) -> DamagedPart {
    DamagedPart {
        module,
        condition: ConditionPercent::new(percent),
    }
}

pub fn is_engine(module: Module) -> bool {
    matches!(module, Module::Engine(_))
}

pub fn is_jets(module: Module) -> bool {
    matches!(module, Module::Jets(_))
}

/// Two overwhelming hits in one tick: the first breaks the shield, the second the hull. They
/// land in the ship's middle, on its core, so wherever it is, they break no engine or jet.
pub fn destroy_ship(app: &mut App, ship: Entity) {
    let middle = app
        .world()
        .get::<avian2d::prelude::Position>(ship)
        .unwrap()
        .0;
    hit_at(app, ship, 1000.0, middle);
    hit_at(app, ship, 1000.0, middle);
    for _ in 0..3 {
        app.update();
    }
}

/// Destroys `ship` with a weak hit on its core, so that it ends as a derelict.
pub fn bring_down(app: &mut App, ship: Entity) {
    let middle = pos(app, ship);
    let mut entity = app.world_mut().entity_mut(ship);
    entity.get_mut::<Shield>().unwrap().charge = 0.0;
    entity.get_mut::<Health>().unwrap().current = 0.05;
    hit_at(app, ship, 10.0, middle);
    app.update();
    assert_eq!(ship_end(app, ship), Some(ShipEnd::Derelict));
}

/// How `ship` ended, if it is destroyed.
pub fn ship_end(app: &App, ship: Entity) -> Option<ShipEnd> {
    match app.world().get::<ShipInactive>(ship)? {
        ShipInactive::Destroyed { end, .. } => Some(*end),
        ShipInactive::Aboard | ShipInactive::Extracted { .. } => None,
    }
}

/// All the only derelict holds behind its sealed hatches.
pub fn sealed_stowage(app: &mut App) -> Vec<Stowage> {
    let mut loot = app.world_mut().query::<&kyper_sim::salvage::DerelictLoot>();
    loot.single(app.world()).unwrap().0.clone()
}

/// The same without the materials beside it.
pub fn sealed_loot(app: &mut App) -> Vec<kyper_sim::salvage::Loot> {
    sealed_stowage(app)
        .into_iter()
        .map(|stowage| stowage.loot)
        .collect()
}

/// Everything aboard survives an explosion, for tests of what comes off a ship.
pub fn spare_what_is_aboard(app: &mut App) {
    app.world_mut()
        .resource_mut::<ShipEndConfig>()
        .survival_chance = 1.0;
}

// --- Rocks and drilling ---

pub fn spawn_test_asteroid(app: &mut App, position: Vec2, radius: f32) -> Entity {
    use kyper_sim::asteroid::{AsteroidFieldConfig, asteroid_bundle};
    let config = app.world().resource::<AsteroidFieldConfig>().clone();
    let shape = AsteroidShape::procedural(RockFamily::Boulder, 7, radius);
    app.world_mut()
        .spawn(asteroid_bundle(shape, &config, position, 0.0))
        .id()
}

pub fn total_asteroid_area(app: &mut App) -> (usize, f32) {
    let mut q = app.world_mut().query::<&AsteroidShape>();
    let shapes: Vec<_> = q.iter(app.world()).collect();
    let area = shapes
        .iter()
        .map(|s| kyper_sim::geometry::polygon_area(&s.vertices))
        .sum();
    (shapes.len(), area)
}

/// Puts substances of `kind` into `rock`, as many as keep one ship's drill busy.
pub fn set_deposit(app: &mut App, rock: Entity, kind: DepositKind) {
    set_deposit_feeding(app, rock, kind, 1.0);
}

/// Puts substances of `kind` into `rock` that keep `drills` ships' drills busy.
pub fn set_deposit_feeding(app: &mut App, rock: Entity, kind: DepositKind, drills: f32) {
    let deposit = SubstanceDeposit::feeding(kind, drills, app.world().resource::<DrillConfig>());
    app.world_mut().entity_mut(rock).insert(deposit);
}

/// The units a second all rocks with substances yield together.
pub fn total_richness(app: &mut App) -> f32 {
    let mut deposits = app.world_mut().query::<&SubstanceDeposit>();
    deposits
        .iter(app.world())
        .map(|deposit| deposit.richness)
        .sum()
}

pub fn clamp(app: &App, ship: Entity) -> Clamp {
    *app.world().get::<Clamp>(ship).unwrap()
}

/// A ship below a rock with substances, close enough to drill, its turret on it.
pub fn drilling_setup(kind: DepositKind) -> (App, Entity, Entity) {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 6.5), 4.0);
    app.update();
    set_deposit(&mut app, rock, kind);
    app.world_mut().entity_mut(ship).insert(ShipInput {
        aim: Vec2::Y,
        ..default()
    });
    app.update();
    (app, ship, rock)
}

/// A ship below a bare rock of `radius`, its engines `steering` once it is clamped on.
pub fn pushing_setup(radius: f32) -> (App, Entity, Entity) {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, radius + 2.5), radius);
    app.update();
    beam_and_press_drill(&mut app, ship, Steering::default());
    approach_until_clamped(&mut app, ship);
    run_ticks(&mut app, 64);
    assert!(is_clamped_without_drilling(&app, ship));
    (app, ship, rock)
}

/// Holds the beam on the rock above `ship` until it latches on, presses drill with it, then
/// lets go of both, flying `steering` meanwhile (which the approach ignores).
pub fn beam_and_press_drill(app: &mut App, ship: Entity, steering: Steering) {
    let held = |attach: bool| ShipInput {
        aim: Vec2::Y,
        beam: true,
        attach,
        ..default()
    };
    app.world_mut().entity_mut(ship).insert(held(false));
    run_until(app, 64, |app| {
        app.world()
            .get::<TractorBeam>(ship)
            .unwrap()
            .target()
            .is_some()
    });
    app.world_mut().entity_mut(ship).insert(held(true));
    app.update();
    app.world_mut().entity_mut(ship).insert(ShipInput {
        aim: Vec2::Y,
        steering,
        ..default()
    });
}

/// Runs until the approach clamps the ship on (a few seconds at most).
pub fn approach_until_clamped(app: &mut App, ship: Entity) {
    run_until(app, 64 * 8, |app| clamp(app, ship).is_welded());
    assert!(
        matches!(clamp(app, ship), Clamp::Gripping { .. }),
        "the approach should clamp on: {:?}",
        clamp(app, ship)
    );
}

/// How long the arms take to grip, before the drill starts.
pub fn grip_ticks(app: &App) -> u32 {
    app.world().resource::<ClampConfig>().grip_ticks
}

pub fn is_clamped_without_drilling(app: &App, ship: Entity) -> bool {
    matches!(
        clamp(app, ship),
        Clamp::Clamped {
            drill: Drill::Idle,
            ..
        }
    )
}

/// A wide flat rock: 24 × 6 m, too heavy for a ship to shove about.
pub fn spawn_slab(app: &mut App, position: Vec2) -> Entity {
    let slab = spawn_test_asteroid(app, position, 6.0);
    app.update();
    // In place of the one of its mesh.
    app.world_mut()
        .entity_mut(slab)
        .insert(avian2d::prelude::Collider::rectangle(24.0, 6.0));
    slab
}

/// A ship below a slab, `gap` between its nose and the slab.
pub fn ship_before_slab(fitting: Fitting, gap: f32) -> (App, Entity, Entity) {
    let mut app = empty_app();
    let ship = spawn_test_ship_of(&mut app, fitting, Vec2::ZERO);
    let nose = app.world().get::<ShipStats>(ship).unwrap().bounds().max.y;
    let slab = spawn_slab(&mut app, Vec2::new(0.0, nose + gap + 3.0));
    app.update();
    (app, ship, slab)
}

pub fn weld_joints(app: &mut App) -> usize {
    app.world_mut()
        .query::<&kyper_sim::weld::WeldJointOf>()
        .iter(app.world())
        .count()
}

// --- Machines ---

/// Has `ship` set a rig of `kind` on the rock above it; `None` if it is refused.
pub fn try_set_rig(app: &mut App, ship: Entity, kind: RigKind) -> Option<Entity> {
    give_items(app, ship, kind.item(), 1);
    app.world_mut().entity_mut(ship).insert(ShipInput {
        aim: Vec2::Y,
        use_item: Some(kind.item()),
        ..default()
    });
    app.update();
    app.world_mut()
        .entity_mut(ship)
        .insert(ShipInput::default());
    app.update();
    app.world_mut()
        .query_filtered::<Entity, With<Rig>>()
        .single(app.world())
        .ok()
}

pub fn set_test_rig(app: &mut App, ship: Entity) -> Entity {
    try_set_rig(app, ship, RigKind::Mining).expect("a rig should be set")
}

/// Makes every drill `factor` times as fast, to see in a second what takes a minute.
pub fn speed_up_drills(app: &mut App, factor: f32) {
    let mut config = app.world_mut().resource_mut::<DrillConfig>();
    config.brack_rate *= factor;
    config.halcene_rate *= factor;
    config.morvane_rate *= factor;
}

/// A mining rig of "Rival" on the side of `rock` that faces `direction`.
pub fn spawn_rivals_rig(app: &mut App, rock: Entity, direction: Vec2) -> Entity {
    let position = pos(app, rock);
    let section = app.world().get::<CrossSection>(rock).unwrap();
    let (surface, normal) = section.nearest_surface(direction * 10.0).unwrap();
    let spot = MachineSpot {
        rock,
        surface: position + surface,
        normal,
    };
    let config = app.world().resource::<RigConfig>().clone();
    let rig = kyper_sim::rig::spawn_rig(
        &mut app.world_mut().commands(),
        &config,
        RigKind::Mining,
        Name::new("Rival"),
        spot,
        Isometry2d::from_translation(position),
    );
    app.world_mut().flush();
    rig
}

/// Holds the beam and the attach button on the machine above `ship` for `ticks`, or until it is
/// gone, and returns after how many ticks it was.
pub fn pack_up(app: &mut App, ship: Entity, machine: Entity, ticks: u32) -> Option<u32> {
    let aim = Vec2::Y;
    hold_beam(app, ship, aim, true);
    run_until(app, 64, |app| beam_target(app, ship) == Some(machine));
    app.world_mut().entity_mut(ship).insert(ShipInput {
        aim,
        beam: true,
        attach: true,
        ..default()
    });
    (1..=ticks).find(|_| {
        app.update();
        app.world().get_entity(machine).is_err()
    })
}

pub fn packing(app: &App, ship: Entity) -> Packing {
    *app.world().get::<Packing>(ship).unwrap()
}

/// A depot of "Owner" on the lower side of a rock at (0, 6.5) and 4 m in radius: its pylon hangs
/// from about (0, 2.5) down to -2.7. The ship "Owner" is far off to its left.
pub fn depot_setup() -> (App, Entity, Entity) {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::new(0.0, -6.5));
    app.world_mut().entity_mut(ship).insert(Name::new("Owner"));
    spawn_test_asteroid(&mut app, Vec2::new(0.0, 6.5), 4.0);
    app.update();
    let depot = set_test_depot(&mut app, ship).expect("a depot should be set");
    teleport(&mut app, ship, Vec2::new(-40.0, -30.0));
    set_velocity(&mut app, ship, Vec2::ZERO);
    (app, ship, depot)
}

pub fn set_test_depot(app: &mut App, ship: Entity) -> Option<Entity> {
    give_items(app, ship, ItemKind::CanisterDepot, 1);
    app.world_mut().entity_mut(ship).insert(ShipInput {
        aim: Vec2::Y,
        ..default()
    });
    app.update();
    app.world_mut().entity_mut(ship).insert(ShipInput {
        aim: Vec2::Y,
        use_item: Some(ItemKind::CanisterDepot),
        ..default()
    });
    app.update();
    app.world_mut()
        .entity_mut(ship)
        .insert(ShipInput::default());
    app.update();
    let mut machines = app.world_mut().query::<(Entity, &Machine)>();
    machines
        .iter(app.world())
        .find(|(_, machine)| machine.kind == MachineKind::CanisterDepot)
        .map(|(entity, _)| entity)
}

pub fn custody(app: &App, canister: Entity) -> &Custody {
    &app.world().get::<Canister>(canister).unwrap().custody
}

pub fn is_moored(app: &App, canister: Entity) -> bool {
    matches!(custody(app, canister), Custody::Moored { .. })
}

/// Puts canisters of `units` into the first `count` berths of `depot`.
pub fn moor_canisters(app: &mut App, depot: Entity, count: u8, units: u32) -> Vec<Entity> {
    use avian2d::prelude::{Position, Rotation};
    let config = app.world().resource::<DepotConfig>().clone();
    let rock = app.world().get::<Machine>(depot).unwrap().rock().unwrap();
    let pose = |app: &App, entity: Entity| {
        Isometry2d::new(
            pos(app, entity),
            Rot2::from(*app.world().get::<Rotation>(entity).unwrap()),
        )
    };
    let (rock_pose, depot_pose) = (pose(app, rock), pose(app, depot));
    let moored = (0..count)
        .map(|berth| {
            let at = depot_pose * config.moorings.berth_pose(berth);
            let canister = spawn_loose_canister(app, at.translation, units);
            app.world_mut().entity_mut(canister).insert((
                Canister {
                    substances: brack(units),
                    custody: Custody::Moored {
                        owner: Name::new("Owner"),
                        machine: depot,
                        berth,
                        weld: kyper_sim::weld::Weld::new(rock, rock_pose, at),
                    },
                },
                Position(at.translation),
                Rotation::from(at.rotation),
            ));
            canister
        })
        .collect();
    app.update();
    moored
}

pub fn collectors(app: &mut App) -> Vec<Entity> {
    let mut tugs = app.world_mut().query::<(Entity, &Tug)>();
    tugs.iter(app.world())
        .filter(|(_, tug)| matches!(tug.kind, TugKind::MachineCollector { .. }))
        .map(|(entity, _)| entity)
        .collect()
}

pub fn spawn_test_sentry(app: &mut App, rock: Entity, direction: Vec2) -> Entity {
    use avian2d::prelude::{Position, Rotation};
    let config = app.world().resource::<SentryConfig>().clone();
    let rock_position = app.world().get::<Position>(rock).unwrap().0;
    let rock_rotation = Rot2::from(*app.world().get::<Rotation>(rock).unwrap());
    let section = app.world().get::<CrossSection>(rock).unwrap().clone();
    let sentry = {
        let mut commands = app.world_mut().commands();
        kyper_sim::sentry::spawn_sentry(
            &mut commands,
            &config,
            rock,
            rock_position,
            rock_rotation,
            &section,
            direction,
        )
    };
    app.world_mut().flush();
    sentry.expect("the rock should have a surface in that direction")
}

/// Has `ship` use a sentry kit along `aim`, and returns the sentry it set, if it did.
pub fn use_sentry_kit(app: &mut App, ship: Entity, aim: Vec2) -> Option<Entity> {
    let sentries = |app: &mut App| -> Vec<Entity> {
        app.world_mut()
            .query_filtered::<Entity, With<Sentry>>()
            .iter(app.world())
            .collect()
    };
    let before = sentries(app);
    app.world_mut().entity_mut(ship).insert(ShipInput {
        aim,
        use_item: Some(ItemKind::SentryKit),
        ..default()
    });
    app.update();
    app.world_mut()
        .entity_mut(ship)
        .insert(ShipInput::default());
    app.update();
    sentries(app)
        .into_iter()
        .find(|sentry| !before.contains(sentry))
}

pub fn sentry_target(app: &App, sentry: Entity) -> Option<Entity> {
    match app.world().get::<Sentry>(sentry)?.mode {
        SentryMode::Tracking { target, .. } if is_at_work(app, sentry) => Some(target),
        SentryMode::Tracking { .. }
        | SentryMode::Sweeping { .. }
        | SentryMode::Searching { .. } => None,
    }
}

pub fn is_at_work(app: &App, machine: Entity) -> bool {
    app.world().get::<Machine>(machine).unwrap().is_working()
}

pub fn stock(app: &mut App, entity: Entity, store: Substances, empty_canisters: u32) {
    let mut synthesizer = app.world_mut().get_mut::<Synthesizer>(entity).unwrap();
    synthesizer.store = store;
    synthesizer.empty_canisters = empty_canisters;
}

pub fn mix(brack: u32, halcene: u32) -> Substances {
    let mut substances = Substances::of(SubstanceKind::Brack, brack);
    substances.add(Substances::of(SubstanceKind::Halcene, halcene));
    substances
}

// --- Substances, items and the hold ---

pub fn brack(units: u32) -> Substances {
    Substances::of(SubstanceKind::Brack, units)
}

pub fn test_substances(units: u32) -> Pickup {
    Pickup::Substances {
        kind: SubstanceKind::Brack,
        units,
    }
}

/// How many substance units `ship`'s empty hold takes.
pub fn substance_capacity(app: &App, ship: Entity) -> u32 {
    let config = app.world().resource::<HoldConfig>();
    app.world().get::<Hold>(ship).unwrap().capacity_grams() / config.substance_grams
}

pub fn held_substances(app: &App, ship: Entity) -> u32 {
    app.world().get::<Hold>(ship).unwrap().substances().units()
}

pub fn load_substances(app: &mut App, ship: Entity, units: u32) {
    app.world_mut()
        .get_mut::<Hold>(ship)
        .unwrap()
        .set_substances(brack(units));
}

/// Substances that make a pilot's hold heavy enough to evacuate (`AiConfig::evacuate_fill`).
pub fn heavy_load(app: &App, ai: Entity) -> u32 {
    substance_capacity(app, ai) * 2 / 3
}

pub fn loose_units(app: &mut App) -> u32 {
    let mut q = app.world_mut().query::<&Pickup>();
    q.iter(app.world())
        .map(|pickup| match pickup {
            Pickup::Substances { units, .. } => *units,
            Pickup::Item(_)
            | Pickup::Weapon(_)
            | Pickup::Module(_)
            | Pickup::DamagedPart(_)
            | Pickup::Valuable(_)
            | Pickup::Material(_) => 0,
        })
        .sum()
}

/// Units in a loose chunk of substances.
pub fn units_in(app: &App, pickup: Entity) -> u32 {
    app.world().get::<Pickup>(pickup).unwrap().units()
}

pub fn spawn_test_pickup(app: &mut App, position: Vec2, pickup: Pickup) -> Entity {
    use avian2d::prelude::Position;
    use kyper_sim::pickup::pickup_physics;
    let config = app.world().resource::<PickupConfig>().clone();
    app.world_mut()
        .spawn((
            pickup,
            pickup_physics(&config),
            Position(position),
            Transform::from_translation(position.extend(0.0)),
        ))
        .id()
}

pub fn pickups(app: &mut App) -> Vec<Pickup> {
    let mut pickups = app.world_mut().query::<&Pickup>();
    pickups.iter(app.world()).cloned().collect()
}

pub fn loose_items(app: &mut App, kind: ItemKind) -> usize {
    let mut pickups = app.world_mut().query::<&Pickup>();
    pickups
        .iter(app.world())
        .filter(|pickup| **pickup == Pickup::Item(kind))
        .count()
}

pub fn canisters(app: &mut App) -> Vec<(Entity, Canister)> {
    let mut q = app.world_mut().query::<(Entity, &Canister)>();
    q.iter(app.world())
        .map(|(entity, canister)| (entity, canister.clone()))
        .collect()
}

pub fn spawn_loose_canister(app: &mut App, position: Vec2, units: u32) -> Entity {
    use kyper_sim::canister::canister_bundle;
    let config = app.world().resource::<CanisterConfig>().clone();
    let canister = Canister::unowned(brack(units));
    app.world_mut()
        .spawn(canister_bundle(&config, canister, position, Rot2::IDENTITY))
        .id()
}

/// A canister that a machine of `owner` pushed out.
pub fn spawn_pushed_out_canister(app: &mut App, owner: &str, at: Vec2, units: u32) -> Entity {
    let canister = spawn_loose_canister(app, at, units);
    app.world_mut()
        .get_mut::<Canister>(canister)
        .unwrap()
        .custody = Custody::PushedOut {
        owner: Name::new(owner.to_string()),
    };
    canister
}

/// Puts a canister of `units` Brack with full health on `ship`'s `mount`.
pub fn mount_canister(app: &mut App, ship: Entity, mount: usize, units: u32) {
    let max_health = app.world().resource::<CanisterConfig>().max_health;
    let mounted = app
        .world_mut()
        .get_mut::<CanisterMounts>(ship)
        .unwrap()
        .mount(
            mount,
            MountedCanister {
                substances: brack(units),
                health: Health::new(max_health),
            },
        );
    assert!(mounted);
}

pub fn give_items(app: &mut App, ship: Entity, kind: ItemKind, count: u32) {
    let config = app.world().resource::<HoldConfig>().clone();
    let mut hold = app.world_mut().get_mut::<Hold>(ship).unwrap();
    for _ in 0..count {
        assert!(hold.add(Thing::Item(kind), &config));
    }
}

pub fn item_count(app: &App, ship: Entity, kind: ItemKind) -> u32 {
    app.world().get::<Hold>(ship).unwrap().count(kind)
}

pub fn item_use(app: &App, ship: Entity) -> ItemUse {
    *app.world().get::<ItemUse>(ship).unwrap()
}

pub fn press_use(app: &mut App, ship: Entity, kind: ItemKind) {
    let use_item = Some(kind);
    press(
        app,
        ship,
        ShipInput {
            use_item,
            ..default()
        },
    );
}

pub fn use_ticks(app: &App) -> u32 {
    app.world().resource::<ItemConfig>().use_ticks
}

/// Turns `ship`'s turret to `aim`, then presses `kind`'s use button for a tick.
pub fn launch_item(app: &mut App, ship: Entity, kind: ItemKind, aim: Vec2) {
    app.world_mut()
        .entity_mut(ship)
        .insert(ShipInput { aim, ..default() });
    app.update();
    app.world_mut().entity_mut(ship).insert(ShipInput {
        aim,
        use_item: Some(kind),
        ..default()
    });
    app.update();
    app.world_mut()
        .entity_mut(ship)
        .insert(ShipInput { aim, ..default() });
}

/// Presses the inventory `action` once, holding the rest of the ship's input: held for a
/// few ticks, then let go.
pub fn press_inventory(app: &mut App, ship: Entity, action: InventoryAction) {
    let held = *app.world().get::<ShipInput>(ship).unwrap();
    app.world_mut().entity_mut(ship).insert(ShipInput {
        inventory: Some(action),
        ..held
    });
    for _ in 0..3 {
        app.update();
    }
    app.world_mut().entity_mut(ship).insert(ShipInput {
        inventory: None,
        ..held
    });
    app.update();
}

/// The ship's beam lets go, latches onto `pickup` once the turret points at it, and stays on.
pub fn beam_pickup(app: &mut App, ship: Entity, pickup: Entity) {
    app.world_mut()
        .entity_mut(ship)
        .insert(ShipInput::default());
    app.update();
    // It may drift.
    for _ in 0..64 {
        if beam_target(app, ship) == Some(pickup) {
            return;
        }
        let aim = pos(app, pickup) - pos(app, ship);
        app.world_mut().entity_mut(ship).insert(ShipInput {
            beam: true,
            aim,
            ..default()
        });
        app.update();
    }
    panic!("the beam holds {:?}", beam_target(app, ship));
}

pub fn beam_target(app: &App, ship: Entity) -> Option<Entity> {
    app.world().get::<TractorBeam>(ship).unwrap().target()
}

/// Taps Take and lets go of everything, the beam button too, right after.
pub fn tap_take(app: &mut App, ship: Entity, pickup: Entity) {
    let held = *app.world().get::<ShipInput>(ship).unwrap();
    app.world_mut().entity_mut(ship).insert(ShipInput {
        inventory: Some(InventoryAction::Take(pickup)),
        ..held
    });
    app.update();
    app.world_mut()
        .entity_mut(ship)
        .insert(ShipInput::default());
}

/// Holds the beam on (or off), aimed along `aim`.
pub fn hold_beam(app: &mut App, ship: Entity, aim: Vec2, held: bool) {
    app.world_mut().entity_mut(ship).insert(ShipInput {
        beam: held,
        aim,
        ..default()
    });
}

// --- Transports ---

/// The extraction zone of the grid cell `point` lies in.
pub fn spawn_test_zone(app: &mut App, point: Vec2) -> Entity {
    app.world_mut().spawn(ExtractionZone::at(point)).id()
}

/// A transport waiting at `beacon` for `caller` to dock, facing +Y.
pub fn spawn_test_transport(app: &mut App, caller: Entity, beacon: Vec2) -> Entity {
    spawn_test_transport_in(
        app,
        caller,
        beacon,
        TransportState::Waiting {
            departs_tick: u64::MAX,
        },
    )
}

/// A transport for `caller` at `beacon` in `state`, facing +Y.
pub fn spawn_test_transport_in(
    app: &mut App,
    caller: Entity,
    beacon: Vec2,
    state: TransportState,
) -> Entity {
    use kyper_sim::transport::transport_bundle;
    let config = app.world().resource::<TransportConfig>().clone();
    app.world_mut()
        .spawn(transport_bundle(&config, caller, beacon, Vec2::Y, state))
        .id()
}

pub fn transports(app: &mut App) -> Vec<(Entity, Transport)> {
    let mut q = app.world_mut().query::<(Entity, &Transport)>();
    q.iter(app.world()).map(|(e, t)| (e, *t)).collect()
}

pub fn transport_state(app: &App, transport: Entity) -> TransportState {
    app.world().get::<Transport>(transport).unwrap().state
}

/// The substances aboard `transport`.
pub fn load(app: &App, transport: Entity) -> u32 {
    app.world()
        .get::<Transport>(transport)
        .unwrap()
        .load()
        .units()
}

/// Puts `units` aboard `transport`, filling its containers in order.
pub fn stow(app: &mut App, transport: Entity, units: u32) {
    let capacity = app.world().resource::<TransportConfig>().container_capacity;
    app.world_mut()
        .get_mut::<Transport>(transport)
        .unwrap()
        .stow(brack(units), capacity);
}

/// Puts `ship`'s beam on `transport` at `anchor` (its frame).
pub fn beam_transport(app: &mut App, ship: Entity, transport: Entity, anchor: Vec2) {
    app.world_mut()
        .entity_mut(ship)
        .insert(TractorBeam::Attached {
            target: transport,
            local_anchor: anchor,
            pull: BeamPull::Rope { length: 20.0 },
            tension: 0.0,
        });
}

/// A press of the attach button with the beam button held.
pub fn press_attach(app: &mut App, ship: Entity) {
    let held = |attach| ShipInput {
        beam: true,
        attach,
        ..default()
    };
    app.world_mut().entity_mut(ship).insert(held(true));
    app.update();
    app.world_mut().entity_mut(ship).insert(held(false));
    app.update();
}

/// Starts docking with the beam on the middle of the stern, then lets go of all buttons.
pub fn start_docking(app: &mut App, ship: Entity, transport: Entity) {
    app.update();
    let stern = app.world().resource::<TransportConfig>().winch();
    beam_transport(app, ship, transport, stern);
    press_attach(app, ship);
    app.world_mut()
        .entity_mut(ship)
        .insert(ShipInput::default());
    let state = transport_state(app, transport);
    assert!(
        matches!(state, TransportState::Docking { .. }),
        "docking should start: {state:?}"
    );
}

pub fn is_aboard(app: &App, ship: Entity) -> bool {
    app.world().get::<ShipInactive>(ship) == Some(&ShipInactive::Aboard)
}

/// Where transports warped out so far.
pub fn warp_outs(app: &mut App) -> Vec<Vec2> {
    use avian2d::prelude::Position;
    let mut q = app.world_mut().query_filtered::<&Position, With<WarpOut>>();
    q.iter(app.world()).map(|position| position.0).collect()
}

// --- Sight ---

/// Star towards +X; a rock at (10, 0) shades the area just left of it.
/// Observer A at (4, 20), target B at (4, 0) inside the shadow.
pub fn visibility_scene() -> (App, Entity, Entity) {
    let mut app = empty_app();
    app.world_mut().resource_mut::<LightConfig>().star_azimuth = 0.0;
    spawn_test_asteroid(&mut app, Vec2::new(10.0, 0.0), 4.0);
    let a = spawn_test_ship(&mut app, Vec2::new(4.0, 20.0));
    let b = spawn_test_ship(&mut app, Vec2::new(4.0, 0.0));
    app.update();
    app.update();
    (app, a, b)
}

pub fn sees(app: &App, observer: Entity, target: Entity) -> bool {
    app.world()
        .get::<Sight>(observer)
        .unwrap()
        .visible
        .contains(&target)
}

pub fn contacts(app: &App, observer: Entity) -> Vec<kyper_sim::light::Contact> {
    app.world().get::<Sight>(observer).unwrap().contacts.clone()
}

pub fn probes(app: &mut App) -> Vec<(Entity, Probe, Vec2)> {
    use avian2d::prelude::Position;
    app.world_mut()
        .query::<(Entity, &Probe, &Position)>()
        .iter(app.world())
        .map(|(entity, probe, position)| (entity, *probe, position.0))
        .collect()
}

pub fn guard_probes(app: &mut App) -> Vec<Vec2> {
    app.world_mut()
        .query_filtered::<&avian2d::prelude::Position, With<GuardProbe>>()
        .iter(app.world())
        .map(|position| position.0)
        .collect()
}

// --- Hazards and derelicts ---

pub fn spawn_test_mine(app: &mut App, position: Vec2) -> Entity {
    let config = app.world().resource::<MineConfig>().clone();
    app.world_mut()
        .spawn(kyper_sim::mine::mine_bundle(
            &config,
            MineKind::Field,
            position,
        ))
        .id()
}

pub fn spawn_test_seeker(app: &mut App, position: Vec2) -> Entity {
    let config = app.world().resource::<SeekerConfig>().clone();
    app.world_mut()
        .spawn(kyper_sim::seeker::seeker_bundle(&config, position))
        .id()
}

pub fn spawn_test_grappler(app: &mut App, position: Vec2) -> Entity {
    let config = app.world().resource::<GrapplerConfig>().clone();
    app.world_mut()
        .spawn(kyper_sim::grappler::grappler_bundle(&config, position))
        .id()
}

pub fn grappler(app: &App, drone: Entity) -> Grappler {
    *app.world().get::<Grappler>(drone).unwrap()
}

pub fn spawn_test_nest(app: &mut App, position: Vec2) -> (Entity, Entity) {
    use kyper_sim::{scavenger::nest_bundle, tug::tug_bundle};
    let tug_config = app.world().resource::<TugConfig>().clone();
    let config = app.world().resource::<ScavengerConfig>().clone();
    let nest = app.world_mut().spawn(nest_bundle(&config, position)).id();
    let drone = app
        .world_mut()
        .spawn(tug_bundle(
            &tug_config,
            TugKind::Scavenger,
            nest,
            position + Vec2::new(0.0, 4.0),
        ))
        .id();
    (nest, drone)
}

pub fn task(app: &App, drone: Entity) -> TugTask {
    app.world().get::<Tug>(drone).unwrap().task
}

/// A derelict at `position`, unrotated, whose first spot holds `loot`.
pub fn spawn_test_derelict(
    app: &mut App,
    kind: DerelictKind,
    position: Vec2,
    loot: kyper_sim::salvage::Loot,
) -> Entity {
    use kyper_sim::salvage::{DerelictLoot, derelict_bundle};
    let config = app.world().resource::<SalvageConfig>().clone();
    let modules = app.world().resource::<ModuleConfig>().clone();
    let bundle = derelict_bundle(
        &mut app.world_mut().resource_mut::<SimRng>(),
        &config,
        &modules,
        kind,
        position,
        0.0,
    );
    let derelict = app.world_mut().spawn(bundle).id();
    app.world_mut().get_mut::<DerelictLoot>(derelict).unwrap().0[0] = loot.into();
    derelict
}

pub fn spot_state(app: &App, derelict: Entity) -> SpotState {
    app.world().get::<Derelict>(derelict).unwrap().spots[0].state
}

pub fn salvage_state(app: &App, ship: Entity) -> Salvage {
    *app.world().get::<Salvage>(ship).unwrap()
}

// --- AI pilots ---

pub fn spawn_test_ai(app: &mut App, position: Vec2) -> Entity {
    let config = app.world().resource::<ShipConfig>().clone();
    let ship = {
        let mut commands = app.world_mut().commands();
        spawn_ai_ship(&mut commands, &config, position)
    };
    app.world_mut().flush();
    ship
}

/// An AI pilot that waits until it sees before it makes up its mind.
pub fn spawn_waiting_ai(app: &mut App, position: Vec2) -> Entity {
    let pilot = spawn_test_ai(app, position);
    let tick = app.world().resource::<SimTick>().0;
    app.world_mut()
        .get_mut::<AiPilot>(pilot)
        .unwrap()
        .next_think_tick = tick + 4;
    pilot
}

/// A pilot whose aim is perfect, so a test checks its choices and not its luck.
pub fn spawn_sharp_ai(app: &mut App, position: Vec2) -> Entity {
    app.world_mut().resource_mut::<AiConfig>().aim_error = 0.0;
    spawn_test_ai(app, position)
}

pub fn temper(app: &mut App, ai: Entity, temperament: Temperament) {
    app.world_mut().get_mut::<AiPilot>(ai).unwrap().temperament = temperament;
}

pub fn ai_goal(app: &App, ai: Entity) -> AiGoal {
    app.world().get::<AiPilot>(ai).unwrap().goal
}

/// Runs for `ticks`, or until the pilot used up its `kind`; whether it did.
pub fn uses_item(app: &mut App, ai: Entity, kind: ItemKind, ticks: u32) -> bool {
    happens_within(app, ticks, |app| item_count(app, ai, kind) == 0)
}

/// Star towards +X: a pilot in the shadow of the rock at (10, 0), and a rival in the light
/// that comes its way.
pub fn ambush_scene() -> (App, Entity, Entity) {
    let mut app = empty_app();
    app.world_mut().resource_mut::<LightConfig>().star_azimuth = 0.0;
    app.world_mut().resource_mut::<AiConfig>().aim_error = 0.0;
    spawn_test_asteroid(&mut app, Vec2::new(10.0, 0.0), 4.0);
    settle(&mut app);
    let pilot = spawn_waiting_ai(&mut app, Vec2::new(3.0, 0.0));
    let rival = spawn_test_ship(&mut app, Vec2::new(3.0, 27.0));
    (app, pilot, rival)
}

// --- Guards ---

/// A squad of `alert` with its ships at `slots` (the first the leader), heading `inward`;
/// its ships.
pub fn spawn_test_squad(
    app: &mut App,
    alert: GuardAlert,
    slots: &[Vec2],
    inward: Vec2,
) -> Vec<Entity> {
    let config = app.world().resource::<GuardConfig>().clone();
    let stage = alert.stage(&config).unwrap().clone();
    let ship_config = app.world().resource::<ShipConfig>().clone();
    let now = tick(app);
    let squad = app
        .world_mut()
        .resource_scope(|world, mut rng: Mut<SimRng>| {
            let mut commands = world.commands();
            spawn_squad_at(
                &mut commands,
                &mut rng,
                &config,
                &stage,
                &ship_config,
                slots,
                Dir2::new(inward).unwrap(),
                now,
                1,
            )
        });
    app.world_mut().flush();
    app.world()
        .get::<GuardSquad>(squad)
        .unwrap()
        .members
        .clone()
}

pub fn spawn_test_scout(app: &mut App, position: Vec2) -> Entity {
    let config = app.world().resource::<GuardConfig>().clone();
    let scout = app
        .world_mut()
        .spawn(guard_scout_bundle(&config, position, Dir2::NEG_Y, position))
        .id();
    app.world_mut().flush();
    scout
}

pub fn spawn_test_guard_probe(app: &mut App, position: Vec2) -> Entity {
    let config = app.world().resource::<GuardConfig>().clone();
    let now = tick(app);
    let probe = spawn_guard_probe(&mut app.world_mut().commands(), &config, position, now);
    app.world_mut().flush();
    probe
}

/// Puts a data core of `class` aboard `guard` instead of what it came in with.
pub fn give_data_core(app: &mut App, guard: Entity, class: Rarity) {
    let mut hold = app.world_mut().get_mut::<Hold>(guard).unwrap();
    for held in hold.valuables().to_vec() {
        hold.take(Thing::Valuable(held), 1);
    }
    hold.put_gear(&Gear {
        valuables: vec![Valuable::DataCore(class)],
        ..default()
    });
}

// --- Loadouts ---

/// The light stock fitting of own modules, a grenade launcher and a shield charge.
pub fn test_loadout() -> Loadout {
    Loadout {
        fitting: LoadoutFitting::whole(&StockFitting::Light.fitting()),
        own_weapon: Some(WeaponKind::GrenadeLauncher),
        carried: Gear {
            items: vec![ItemKind::ShieldCharge],
            ..default()
        },
    }
}

/// A ship named `P1`, which takes in [`test_loadout`].
pub fn spawn_outfitted_ship(app: &mut App, position: Vec2) -> Entity {
    spawn_ship_with(app, position, test_loadout())
}

/// A ship named `P1`, which takes in `loadout`.
pub fn spawn_ship_with(app: &mut App, position: Vec2, loadout: Loadout) -> Entity {
    app.world_mut()
        .resource_mut::<MatchSettings>()
        .loadouts
        .insert("P1".into(), loadout);
    let ship = spawn_test_ship(app, position);
    app.world_mut().entity_mut(ship).insert(Name::new("P1"));
    app.update();
    ship
}

/// An AI pilot takes over `ship`, to fly another run a second after this one ends.
pub fn hand_to_pilot(app: &mut App, ship: Entity) {
    app.world_mut().resource_mut::<AiConfig>().next_run = Some(NextRunConfig {
        after_ticks: 64,
        least_left_ticks: 0,
    });
    app.world_mut().entity_mut(ship).insert(AiPilot::default());
}

/// Until the pilot of `ship` is on its next run (see [`hand_to_pilot`]).
pub fn run_until_next_run(app: &mut App, ship: Entity) {
    run_until(app, 64 + 5, |app| {
        app.world().get::<ShipInactive>(ship).is_none()
    });
    assert!(app.world().get::<ShipInactive>(ship).is_none(), "back");
}

/// What `ship` took into the match.
pub fn taken_in(app: &App, ship: Entity) -> Gear {
    app.world().get::<TakenIn>(ship).unwrap().0.clone()
}

/// Flies the free loadout: the cannon, an empty hold, the free fitting (once it is
/// built again).
pub fn is_free(app: &App, ship: Entity) -> bool {
    app.world().get::<Weapons>(ship).unwrap().fitted() == Loadout::FREE_WEAPON
        && app.world().get::<Hold>(ship).unwrap().gear().is_empty()
        && *app.world().get::<Loadout>(ship).unwrap() == Loadout::default()
}

/// Puts a spare `kind` into the ship's hold, as if found.
pub fn give_spare(app: &mut App, ship: Entity, kind: WeaponKind) {
    let config = app.world().resource::<HoldConfig>().clone();
    let mut hold = app.world_mut().get_mut::<Hold>(ship).unwrap();
    assert!(hold.add(Thing::Weapon(kind), &config));
}

// --- The turn assist ---

/// A steering mode in which the hull turns towards the thrust by itself.
pub type SelfTurning = fn(Vec2) -> Steering;

pub const SELF_TURNING: [(&str, SelfTurning); 2] = [
    ("twin-stick", |thrust| Steering::Absolute { thrust }),
    ("point", |thrust| Steering::Point {
        thrust,
        heading: PointHeading::FollowThrust,
    }),
];

/// Puts `ship` at `position`, heading for `+X`.
pub fn lay_along_x(app: &mut App, ship: Entity, position: Vec2) {
    use avian2d::prelude::{Position, Rotation};
    let rotation = Rotation::degrees(-90.0);
    app.world_mut().entity_mut(ship).insert((
        Position(position),
        rotation,
        Transform::from_translation(position.extend(0.0)).with_rotation(rotation.into()),
    ));
    app.update();
}

/// A long ship heading for `+X`, its side to a slab above it, `gap` away.
pub fn long_ship_beside_slab(gap: f32) -> (App, Entity, Entity) {
    let mut app = empty_app();
    let ship = spawn_test_ship_of(&mut app, long_fitting(), Vec2::ZERO);
    let slab = spawn_slab(&mut app, Vec2::new(0.0, 13.0));
    lay_along_x(&mut app, ship, Vec2::ZERO);
    let too_far = hull_gap(&app, ship, slab) - gap;
    lay_along_x(&mut app, ship, Vec2::Y * too_far);
    assert!((hull_gap(&app, ship, slab) - gap).abs() < 0.01);
    app.update();
    (app, ship, slab)
}

pub fn is_turn_blocked(app: &App, ship: Entity) -> bool {
    match app.world().get::<HullTurn>(ship).unwrap() {
        HullTurn::Free => false,
        HullTurn::Blocked => true,
    }
}

/// What a flight past an obstacle came to.
#[derive(Debug)]
pub struct Flight {
    pub closest: f32,
    /// How often the assist began to hold the turn back.
    pub blocks: u32,
}

pub fn fly_past(app: &mut App, ship: Entity, obstacle: Entity, ticks: u32) -> Flight {
    let mut flight = Flight {
        closest: f32::INFINITY,
        blocks: 0,
    };
    let mut was_blocked = false;
    for _ in 0..ticks {
        app.update();
        flight.closest = flight.closest.min(hull_gap(app, ship, obstacle));
        let blocked = is_turn_blocked(app, ship);
        flight.blocks += u32::from(blocked && !was_blocked);
        was_blocked = blocked;
    }
    flight
}

// --- Towing ---

/// Tows `load` (8 m above the ship) at full thrust straight away from it for `secs`, and
/// returns the load's speed after each second and its mass.
pub fn tow(app: &mut App, ship: Entity, load: Entity, secs: u32) -> (Vec<f32>, f32) {
    use avian2d::prelude::{ComputedMass, LinearVelocity};
    hold_beam(app, ship, Vec2::Y, true);
    app.update();
    app.update();
    assert!(
        matches!(app.world().get::<TractorBeam>(ship), Some(TractorBeam::Attached { target, .. }) if *target == load)
    );
    app.world_mut().entity_mut(ship).insert(ShipInput {
        beam: true,
        aim: Vec2::Y,
        steering: Steering::Absolute { thrust: -Vec2::Y },
        ..default()
    });
    let mut speeds = Vec::new();
    for _ in 0..secs {
        for _ in 0..64 {
            app.update();
        }
        speeds.push(app.world().get::<LinearVelocity>(load).unwrap().length());
    }
    (
        speeds,
        app.world().get::<ComputedMass>(load).unwrap().value(),
    )
}
