//! The warp, the one way in and out of the arena: a transport coming to its beacon or leaving
//! over the edge, and a Guard squad coming in. Presentation only.
//!
//! Space gathers along the line of the warp while it is coming ([`GatheringWarp`], which follows the
//! transport's state), tears open in a flash with a shock ring that pushes the dust aside,
//! and settles again ([`TornSpace`], shown once per warp). The hull stretches into place, or
//! away. All of it is one material ([`WarpMaterial`]) with a different line, size and light.

use avian2d::prelude::{LinearVelocity, Position};
use bevy::{camera::visibility::RenderLayers, prelude::*};
use kyper_sim::{
    TICK_HZ,
    arena::{ArenaConfig, ArenaPart},
    prelude::*,
    transport::WarpOut,
};
use lightyear::prelude::ConfirmedHistory;

use crate::{
    GameState, LocalShips,
    confirmed::confirmed_state,
    explosion::{ExpiresAfter, ExplosionAssets, FadingFlash, spawn_blast_dust},
    guards::GUARD_LIGHT,
    lighting::{LightPool, WarpMaterial, WarpParams},
    models::{Model, Models},
    render::evac_color,
};

/// Below the marks drawn over the plane (`render::BEAM_Z`).
const WARP_Z: f32 = 0.35;
/// How long (s) torn space takes to settle. `tear_open` in `warp_material.wesl` has faded by
/// then.
const SETTLING_SECS: f32 = 2.4;
/// How long (s) a hull takes to stretch into place, or away.
const STRETCH_SECS: f32 = 0.32;
/// How much longer a hull is where it is stretched most, and how much narrower.
const STRETCHED: Vec2 = Vec2::new(0.35, 6.0);
/// From how far (m) a hull comes, or how far it gets, while it stretches.
const STRETCH_DISTANCE: f32 = 55.0;
/// Space ahead of a leaving transport gathers for this long (s) before it reaches the edge.
const DEPARTURE_BUILD_UP_SECS: f32 = 2.0;
/// How far (m) past the edge a leaving transport tears space open.
const DEPARTURE_TEAR: f32 = 45.0;
/// How far (m) a transport's shock ring runs, and a Guard's.
const TRANSPORT_RING_REACH: f32 = 26.0;
const GUARD_RING_REACH: f32 = 9.0;
/// Half a Guard ship's size (m) as its warp takes it, and how far behind it the tear starts.
const GUARD_HULL: Vec2 = Vec2::new(0.9, 1.5);
const GUARD_TEAR: f32 = 20.0;
/// A transport's warp is violet blue, apart from the Guards' icy white.
const TRANSPORT_LIGHT: LinearRgba = LinearRgba::rgb(0.38, 0.5, 1.7);

/// [`SpaceGathers`] is told this long (s) before the warp, or as soon as space gathers.
pub const LAST_STRETCH_SECS: f32 = 3.0;

const FLASH_SECS: f32 = 0.7;
const FLASH_BRIGHTNESS: f32 = 6.0;
/// The flash lights the world out to this many times the shock ring's reach.
const FLASH_REACH: f32 = 1.6;
/// Dust is thrown up along the tear this far apart (m), by blasts of this radius (m) for every
/// metre the shock ring runs.
const DUST_SPACING: f32 = 14.0;
const DUST_BLAST_SHARE: f32 = 0.13;

pub fn plugin(app: &mut App) {
    app.add_message::<SpaceGathers>()
        .add_message::<SpaceTorn>()
        .add_systems(
            Update,
            (
                (bring_in_hulls, show_warp_outs, show_guard_arrivals),
                (gather_warps, settle_torn_space, stretch_hulls),
            )
                .chain(),
        );
}

/// A transport warps in `secs_left` from now, at most [`LAST_STRETCH_SECS`], or leaves: space
/// gathers for it. Once per warp.
#[derive(Message, Debug, Clone, Copy)]
pub struct SpaceGathers {
    pub at: Vec2,
    pub secs_left: f32,
}

/// Space tore open for a warp: shown from now on, once.
#[derive(Message, Debug, Clone, Copy)]
pub struct SpaceTorn {
    pub at: Vec2,
    pub traveller: WarpTraveller,
}

/// What goes through a warp.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WarpTraveller {
    ArrivingTransport,
    LeavingTransport,
    Guard,
}

impl WarpTraveller {
    fn light(self) -> LinearRgba {
        match self {
            Self::ArrivingTransport | Self::LeavingTransport => TRANSPORT_LIGHT,
            Self::Guard => GUARD_LIGHT.to_linear(),
        }
    }

    fn ring_reach(self) -> f32 {
        match self {
            Self::ArrivingTransport | Self::LeavingTransport => TRANSPORT_RING_REACH,
            Self::Guard => GUARD_RING_REACH,
        }
    }
}

/// The line along which space is torn.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Tear {
    traveller: WarpTraveller,
    /// Where the hull comes out, or goes in.
    at: Vec2,
    /// The way the hull flies.
    direction: Dir2,
    /// Half the hull's size (m).
    hull: Vec2,
    /// How far (m) behind and ahead of `at` it reaches.
    behind: f32,
    ahead: f32,
}

impl Tear {
    /// A transport's way to `at`, from the edge.
    fn arrival(at: Vec2, direction: Dir2, config: &TransportConfig, arena: &ArenaConfig) -> Self {
        Self {
            traveller: WarpTraveller::ArrivingTransport,
            at,
            direction,
            hull: config.half_size,
            behind: arena
                .distance_to_exit(at, -direction)
                .max(config.half_size.y * 2.0),
            ahead: config.half_size.y,
        }
    }

    /// A transport's way out over the edge at `at`.
    fn departure(at: Vec2, direction: Dir2, config: &TransportConfig) -> Self {
        Self {
            traveller: WarpTraveller::LeavingTransport,
            at,
            direction,
            hull: config.half_size,
            behind: config.half_size.y,
            ahead: DEPARTURE_TEAR,
        }
    }

    fn guard(at: Vec2, direction: Dir2) -> Self {
        Self {
            traveller: WarpTraveller::Guard,
            at,
            direction,
            hull: GUARD_HULL,
            behind: GUARD_TEAR,
            ahead: GUARD_HULL.y,
        }
    }

    /// Local +y along the way the hull flies.
    fn transform(&self) -> Transform {
        Transform::from_translation(self.at.extend(WARP_Z))
            .with_rotation(Quat::from_rotation_z(Vec2::Y.angle_to(*self.direction)))
    }

    /// A panel over all the warp reaches, its UVs the local position (m).
    fn panel(&self) -> Mesh {
        let reach = self.traveller.ring_reach() * 1.2;
        let area = Rect::new(
            -reach,
            -reach.max(self.behind + 1.0),
            reach,
            reach.max(self.ahead + 1.0),
        );
        let corners = crate::render::rect_corners(area);
        Rectangle::from_size(area.size())
            .mesh()
            .build()
            .with_inserted_attribute(
                Mesh::ATTRIBUTE_POSITION,
                corners.map(|corner| corner.extend(0.0).to_array()).to_vec(),
            )
            .with_inserted_attribute(
                Mesh::ATTRIBUTE_UV_0,
                corners.map(|corner| corner.to_array()).to_vec(),
            )
            .with_inserted_indices(bevy::mesh::Indices::U32(vec![0, 1, 2, 0, 2, 3]))
    }

    fn params(&self, seed: u32) -> WarpParams {
        WarpParams {
            light: self.traveller.light().to_vec3(),
            hull: self.hull,
            tear: Vec2::new(-self.behind, self.ahead),
            ring_reach: self.traveller.ring_reach(),
            seed: (seed % 97) as f32,
            ..default()
        }
    }
}

/// Space gathering for the warp of this transport.
#[derive(Component)]
#[require(DespawnOnExit<GameState> = DespawnOnExit(GameState::Match))]
struct GatheringWarp {
    transport: Entity,
    /// [`SpaceGathers`] was written.
    told: bool,
}

/// Torn space, settling.
#[derive(Component)]
#[require(DespawnOnExit<GameState> = DespawnOnExit(GameState::Match))]
struct TornSpace {
    age: f32,
}

/// A transport's hull while it stretches, drawn in place of the transport.
#[derive(Component)]
#[require(DespawnOnExit<GameState> = DespawnOnExit(GameState::Match))]
struct StretchingHull {
    tear: Tear,
    age: f32,
}

/// How far a transport has come out of its warp, as shown. It warps in once, so a rollback
/// can't show it again.
#[derive(Component)]
enum HullArrival {
    /// Not there yet: not drawn.
    Due,
    /// A [`StretchingHull`] stands in for it.
    Stretching(Timer),
    Arrived,
}

/// Marks a `WarpOut` or `GuardArrival` that has been shown.
#[derive(Component)]
struct Shown;

/// What tearing space open takes.
#[derive(bevy::ecs::system::SystemParam)]
struct WarpEffects<'w, 's> {
    commands: Commands<'w, 's>,
    meshes: ResMut<'w, Assets<Mesh>>,
    materials: ResMut<'w, Assets<WarpMaterial>>,
    dust: Res<'w, ExplosionAssets>,
    models: Res<'w, Models>,
    torn: MessageWriter<'w, SpaceTorn>,
}

impl WarpEffects<'_, '_> {
    fn tear_open(&mut self, tear: Tear, seed: u32) {
        self.torn.write(SpaceTorn {
            at: tear.at,
            traveller: tear.traveller,
        });
        self.commands.spawn((
            Name::new("Torn space"),
            TornSpace { age: 0.0 },
            Mesh3d(self.meshes.add(tear.panel())),
            MeshMaterial3d(self.materials.add(WarpMaterial {
                params: tear.params(seed),
            })),
            tear.transform(),
        ));
        let reach = tear.traveller.ring_reach();
        self.commands.spawn((
            Name::new("Warp flash"),
            LightPool {
                radius: reach * FLASH_REACH,
                brightness: FLASH_BRIGHTNESS,
                color: tear.traveller.light() * 1.2,
            },
            FadingFlash {
                peak: FLASH_BRIGHTNESS,
                age: 0.0,
                duration: FLASH_SECS,
            },
            tear.transform(),
            ExpiresAfter(Timer::from_seconds(FLASH_SECS, TimerMode::Once)),
        ));
        // Where the hull is, and along the tear within the arena.
        let behind = match tear.traveller {
            WarpTraveller::ArrivingTransport => tear.behind,
            WarpTraveller::LeavingTransport | WarpTraveller::Guard => 0.0,
        };
        for index in 0..=(behind / DUST_SPACING) as u32 {
            spawn_blast_dust(
                &mut self.commands,
                &self.dust,
                tear.at - tear.direction * index as f32 * DUST_SPACING,
                reach * DUST_BLAST_SHARE,
                seed.rotate_left(index * 5),
                RenderLayers::default(),
            );
        }
        match tear.traveller {
            WarpTraveller::ArrivingTransport | WarpTraveller::LeavingTransport => {
                let hull = StretchingHull { tear, age: 0.0 };
                let transform = hull.transform();
                let mut hull = self
                    .commands
                    .spawn((Name::new("Stretching hull"), hull, transform));
                self.models
                    .insert_visuals(Model::Transport, &mut hull, None);
            }
            // Under way at once, like any ship.
            WarpTraveller::Guard => {}
        }
    }
}

/// Draws a transport once it has warped in, and tears space open when it does. One already
/// there when the client first hears of it is just there.
fn bring_in_hulls(
    time: Res<Time>,
    config: Res<TransportConfig>,
    arena: Res<ArenaConfig>,
    mut transports: Query<(
        Entity,
        &Transport,
        Option<&ConfirmedHistory<Transport>>,
        &Transform,
        &mut Visibility,
        Option<&mut HullArrival>,
    )>,
    mut effects: WarpEffects,
) {
    for (entity, transport, confirmed, transform, mut visibility, arrival) in &mut transports {
        let is_there = confirmed_state(transport, confirmed)
            .is_some_and(|transport| transport.state.is_materialised());
        let shows = match arrival {
            None => {
                effects.commands.entity(entity).insert(if is_there {
                    HullArrival::Arrived
                } else {
                    HullArrival::Due
                });
                is_there
            }
            Some(mut arrival) => {
                match &mut *arrival {
                    HullArrival::Due if is_there => {
                        let direction = Dir2::new(transform.local_y().truncate());
                        let tear = Tear::arrival(
                            transform.translation.truncate(),
                            direction.unwrap_or(Dir2::Y),
                            &config,
                            &arena,
                        );
                        effects.tear_open(tear, entity.to_bits() as u32);
                        *arrival = HullArrival::Stretching(Timer::from_seconds(
                            STRETCH_SECS,
                            TimerMode::Once,
                        ));
                    }
                    HullArrival::Stretching(timer) => {
                        if timer.tick(time.delta()).is_finished() {
                            *arrival = HullArrival::Arrived;
                        }
                    }
                    HullArrival::Due | HullArrival::Arrived => {}
                }
                matches!(*arrival, HullArrival::Arrived)
            }
        };
        visibility.set_if_neq(if shows {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
    }
}

fn show_warp_outs(
    warps: Query<(Entity, &WarpOut, &Position), Without<Shown>>,
    config: Res<TransportConfig>,
    mut effects: WarpEffects,
) {
    for (entity, warp, position) in &warps {
        effects.commands.entity(entity).insert(Shown);
        let tear = Tear::departure(position.0, warp.direction, &config);
        effects.tear_open(tear, entity.to_bits() as u32);
    }
}

fn show_guard_arrivals(
    arrivals: Query<(Entity, &GuardArrival), Without<Shown>>,
    mut effects: WarpEffects,
) {
    for (entity, arrival) in &arrivals {
        effects.commands.entity(entity).insert(Shown);
        for (index, &ship) in arrival.ships.iter().enumerate() {
            let seed = entity.to_bits() as u32 + index as u32 * 31;
            effects.tear_open(Tear::guard(ship, arrival.inward), seed);
        }
    }
}

/// Space gathering for a transport's next warp.
struct Gathering {
    tear: Tear,
    /// How far it has come (0..1).
    charge: f32,
    secs_left: f32,
}

fn gathering(
    transport: &Transport,
    position: Vec2,
    velocity: Vec2,
    tick: SimTick,
    config: &TransportConfig,
    arena: &ArenaConfig,
) -> Option<Gathering> {
    match transport.state {
        TransportState::WarpingIn { lane, warp_tick } => {
            let direction = Dir2::new(lane.direction()).ok()?;
            let ticks_left = warp_tick.saturating_sub(tick.0) as f32;
            Some(Gathering {
                tear: Tear::arrival(transport.beacon, direction, config, arena),
                charge: 1.0 - ticks_left / config.telegraph_ticks.max(1) as f32,
                secs_left: ticks_left / TICK_HZ as f32,
            })
        }
        TransportState::Departing { .. }
        | TransportState::Hauling { .. }
        | TransportState::LeavingEmpty { .. } => {
            let (direction, speed) = Dir2::new_and_length(velocity).ok()?;
            let distance = if arena.is_inside(ArenaPart::Whole, position, 0.0) {
                arena.distance_to_exit(position, direction)
            } else {
                0.0
            };
            let secs_left = distance / speed;
            (secs_left < DEPARTURE_BUILD_UP_SECS).then(|| Gathering {
                tear: Tear::departure(position + direction * distance, direction, config),
                charge: 1.0 - secs_left / DEPARTURE_BUILD_UP_SECS,
                secs_left,
            })
        }
        TransportState::Aborted { .. }
        | TransportState::Waiting { .. }
        | TransportState::Docking { .. }
        | TransportState::Berthing { .. }
        | TransportState::Loading { .. } => None,
    }
}

fn gather_warps(
    time: Res<Time>,
    tick: Res<SimTick>,
    config: Res<TransportConfig>,
    arena: Res<ArenaConfig>,
    local_ships: Res<LocalShips>,
    transports: Query<(Entity, &Transport, &Position, &LinearVelocity)>,
    mut gathering_warps: Query<(
        Entity,
        &mut GatheringWarp,
        &mut Transform,
        &MeshMaterial3d<WarpMaterial>,
    )>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<WarpMaterial>>,
    mut gathers: MessageWriter<SpaceGathers>,
    mut commands: Commands,
) {
    let warps = |transport: &Transport, position: &Position, velocity: &LinearVelocity| {
        gathering(transport, position.0, velocity.0, *tick, &config, &arena)
    };
    for (entity, warp, _, _) in &gathering_warps {
        let still_gathers =
            transports
                .get(warp.transport)
                .is_ok_and(|(_, transport, position, velocity)| {
                    warps(transport, position, velocity).is_some()
                });
        if !still_gathers {
            commands.entity(entity).despawn();
        }
    }
    for (entity, transport, position, velocity) in &transports {
        let Some(Gathering {
            tear,
            charge,
            secs_left,
        }) = warps(transport, position, velocity)
        else {
            continue;
        };
        let lane_color = match tear.traveller {
            WarpTraveller::ArrivingTransport => {
                evac_color(local_ships.0.contains(&transport.caller))
                    .to_linear()
                    .to_vec3()
            }
            WarpTraveller::LeavingTransport | WarpTraveller::Guard => Vec3::ZERO,
        };
        let params = WarpParams {
            charge,
            lane_color,
            age: -1.0,
            seconds: time.elapsed_secs_wrapped(),
            ..tear.params(entity.to_bits() as u32)
        };
        let shown = gathering_warps
            .iter_mut()
            .find(|(_, warp, _, _)| warp.transport == entity);
        if let Some((_, mut warp, mut transform, material)) = shown {
            if !warp.told && secs_left <= LAST_STRETCH_SECS {
                warp.told = true;
                gathers.write(SpaceGathers {
                    at: tear.at,
                    secs_left,
                });
            }
            *transform = tear.transform();
            if let Some(mut material) = materials.get_mut(&material.0) {
                material.params = params;
            }
        } else {
            commands.spawn((
                Name::new("Gathering warp"),
                GatheringWarp {
                    transport: entity,
                    told: false,
                },
                Mesh3d(meshes.add(tear.panel())),
                MeshMaterial3d(materials.add(WarpMaterial { params })),
                tear.transform(),
            ));
        }
    }
}

fn settle_torn_space(
    time: Res<Time>,
    mut torn: Query<(Entity, &mut TornSpace, &MeshMaterial3d<WarpMaterial>)>,
    mut materials: ResMut<Assets<WarpMaterial>>,
    mut commands: Commands,
) {
    for (entity, mut torn, material) in &mut torn {
        if let Some(mut material) = materials.get_mut(&material.0) {
            material.params.age = torn.age;
        }
        if torn.age > SETTLING_SECS {
            commands.entity(entity).despawn();
        }
        torn.age += time.delta_secs();
    }
}

impl StretchingHull {
    /// Its nose rushes in and slows down as the hull takes its shape, or the other way round.
    fn transform(&self) -> Transform {
        let progress = (self.age / STRETCH_SECS).min(1.0);
        let (stretched, nose) = match self.tear.traveller {
            WarpTraveller::ArrivingTransport | WarpTraveller::Guard => {
                let stretched = (1.0 - progress).powi(3);
                (
                    stretched,
                    -stretched * STRETCH_DISTANCE.min(self.tear.behind),
                )
            }
            WarpTraveller::LeavingTransport => {
                let stretched = progress.powi(2);
                (stretched, stretched * STRETCH_DISTANCE)
            }
        };
        let scale = Vec2::ONE.lerp(STRETCHED, stretched);
        let half_length = self.tear.hull.y;
        let along = nose + half_length - half_length * scale.y;
        let place = self.tear.at + self.tear.direction * along;
        self.tear
            .transform()
            .with_translation(place.extend(0.0))
            .with_scale(scale.extend(1.0))
    }
}

fn stretch_hulls(
    time: Res<Time>,
    mut hulls: Query<(Entity, &mut StretchingHull, &mut Transform)>,
    mut commands: Commands,
) {
    for (entity, mut hull, mut transform) in &mut hulls {
        *transform = hull.transform();
        if hull.age >= STRETCH_SECS {
            commands.entity(entity).despawn();
        }
        hull.age += time.delta_secs();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kyper_sim::transport::Course;

    fn transport(state: TransportState) -> Transport {
        Transport {
            state,
            caller: Entity::PLACEHOLDER,
            beacon: Vec2::ZERO,
            containers: [Container::EMPTY; CONTAINERS],
        }
    }

    #[test]
    fn space_gathers_before_a_transport_leaves_over_the_edge() {
        let config = TransportConfig::default();
        let arena = ArenaConfig::default();
        let edge = arena.distance_to_exit(Vec2::ZERO, Dir2::Y);
        let velocity = Vec2::Y * 5.0;
        let gathers = |state, y| {
            let gathering = gathering(
                &transport(state),
                Vec2::Y * y,
                velocity,
                SimTick(0),
                &config,
                &arena,
            );
            gathering.map(|gathering| (gathering.charge, gathering.tear.at.y))
        };
        let leaving = TransportState::LeavingEmpty {
            course: Course::Heading(Dir2::Y),
        };
        assert!(gathers(leaving, edge - 5.0 * DEPARTURE_BUILD_UP_SECS - 1.0).is_none());
        let (charge, at) = gathers(leaving, edge - 5.0).unwrap();
        assert!((charge - 0.5).abs() < 0.01, "charge {charge}");
        assert!(
            (at - edge).abs() < 0.01,
            "tears at {at}, the edge is at {edge}"
        );
        // Past the edge it is about to go, wherever it is.
        assert_eq!(gathers(leaving, edge + 0.5), Some((1.0, edge + 0.5)));
        let waiting = TransportState::Waiting { departs_tick: 100 };
        assert!(gathers(waiting, edge - 5.0).is_none());
    }

    /// An arriving hull ends up as the transport it stands in for, and a leaving one starts
    /// as it, so neither jumps.
    #[test]
    fn a_stretching_hull_meets_the_transport() {
        let config = TransportConfig::default();
        let at = Vec2::new(12.0, -7.0);
        let arrival = Tear::arrival(at, Dir2::X, &config, &ArenaConfig::default());
        let departure = Tear::departure(at, Dir2::X, &config);
        for (tear, age) in [(arrival, STRETCH_SECS), (departure, 0.0)] {
            let transform = StretchingHull { tear, age }.transform();
            assert!(transform.translation.truncate().distance(at) < 1e-3);
            assert!(transform.scale.distance(Vec3::ONE) < 1e-3);
        }
    }
}
