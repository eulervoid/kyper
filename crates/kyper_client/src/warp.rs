//! The warp, the one way in and out of the arena: a transport coming to its beacon or leaving
//! over the edge, a ship leaving with a warp beacon, and a Guard squad coming in. Presentation
//! only.
//!
//! A ragged rift opens where the hull comes through ([`OpeningRift`], which follows the
//! state of the transport or ship), the hull goes through it, and it closes again ([`PassedRift`], shown once
//! per warp). It mostly bends what is behind it; its light comes second. A transport leaving
//! has a jet of glowing particles shoot out of the rift behind it. All rifts are one material
//! ([`WarpMaterial`]) with a different size and light. The lane's marks are
//! `render::draw_warp_lanes`.

use avian2d::prelude::{LinearVelocity, Position};
use bevy::prelude::*;
use bevy_hanabi::{Gradient, prelude::*};
use kyper_sim::{
    TICK_HZ,
    arena::{ArenaConfig, ArenaPart},
    prelude::*,
    transport::WarpOut,
};
use lightyear::prelude::ConfirmedHistory;

use crate::{
    GameState,
    blast_dust::BLAST_DUST_TEXTURE_SLOTS,
    confirmed::confirmed_state,
    explosion::{ExpiresAfter, ExplosionAssets, FadingFlash, spawn_blast_dust},
    guards::GUARD_LIGHT,
    lighting::{LightPool, MediaGrid, WarpMaterial, WarpParams},
    models::{Model, Models},
    particles::{CoveredOutOfSight, InEachView, LIGHT_VIEW_PROPERTY},
};

/// Below the marks drawn over the plane (`render::BEAM_Z`).
const WARP_Z: f32 = 0.35;
/// How long (s) after the hull went through a rift is gone, by `warp_material.wesl`.
const CLOSING_SECS: f32 = 2.4;
/// A rift that nothing goes through after all closes the way it opened, this much faster.
const BLOCKED_CLOSING_SPEED: f32 = 4.0;
/// How long (s) a hull takes to go through a rift.
const PASSAGE_SECS: f32 = 0.45;
/// How big a hull is deep in the rift, across and along, and how far (m) below the plane, where it
/// fades into the dark.
const DEEP_SCALE: Vec2 = Vec2::new(0.25, 0.5);
const DEPTH: f32 = 7.0;
/// Half a transport's rift by half its hull, and how far (m) from its middle it bends space.
const TRANSPORT_RIFT: Vec2 = Vec2::new(1.7, 1.2);
const TRANSPORT_REACH: f32 = 17.0;
/// Half a Guard ship's size (m), its rift likewise, and how long (s) that takes to open.
const GUARD_HULL: Vec2 = Vec2::new(0.9, 1.5);
const GUARD_RIFT: Vec2 = Vec2::new(2.0, 1.7);
const GUARD_REACH: f32 = 7.0;
const GUARD_OPENING_SECS: f32 = 0.15;
/// A ship's rift opens around it: half its size (m), and how far it bends space.
const SHIP_RIFT: Vec2 = Vec2::new(2.6, 3.6);
const SHIP_REACH: f32 = 10.0;
/// A transport's warp, and a warp beacon's, is violet blue, apart from the Guards' icy white.
const TRANSPORT_LIGHT: LinearRgba = LinearRgba::rgb(0.38, 0.5, 1.7);

/// How long (s) before a transport goes through its rift starts to open.
pub const OPENING_SECS: f32 = 3.0;

/// A short flicker on the surroundings as a hull goes through, by the rift's reach.
const FLASH_SECS: f32 = 0.6;
const FLASH_BRIGHTNESS: f32 = 2.0;
const FLASH_REACH: f32 = 1.4;
/// Dust is thrown up along an arriving transport's lane this far apart (m).
const DUST_SPACING: f32 = 14.0;
/// The radius (m) of the blasts that throw it.
const TRANSPORT_DUST_BLAST: f32 = 3.4;
const SHIP_DUST_BLAST: f32 = 1.8;
const GUARD_DUST_BLAST: f32 = 1.2;

/// The jet starts this long (s) after the hull went in, as its stern is gone.
const JET_DELAY_SECS: f32 = 0.25;
const JET_PARTICLES: f32 = 1100.0;
/// How long (s) it shoots.
const JET_SECS: f32 = 0.7;
const JET_LIFETIME_MIN: f32 = 1.5;
const JET_LIFETIME_MAX: f32 = 5.0;
/// Its particles' speeds (m/s). They get about `speed / JET_DRAG` far.
const JET_SPEED_MIN: f32 = 14.0;
const JET_SPEED_MAX: f32 = 75.0;
const JET_DRAG: f32 = 1.5;
/// How far a particle flies sideways for every metre ahead, at most.
const JET_SPREAD: f32 = 0.3;
/// Over the ships, like an explosion.
const JET_Z: f32 = 0.6;
/// The lights that fly along with the particles, by their speed (m/s) at first.
const JET_LIGHT_SPEEDS: [f32; 3] = [12.0, 28.0, 48.0];
const JET_LIGHT_SECS: f32 = 2.6;
const JET_LIGHT_RADIUS: f32 = 16.0;
const JET_LIGHT_BRIGHTNESS: f32 = 3.0;

pub fn plugin(app: &mut App) {
    app.init_resource::<JetEffect>()
        .add_message::<RiftOpens>()
        .add_message::<RiftPassed>()
        .add_systems(
            Update,
            (
                (bring_in_hulls, show_warp_outs, show_guard_arrivals),
                (
                    open_rifts,
                    close_rifts,
                    close_blocked_rifts,
                    move_passing_hulls,
                    shoot_jets,
                    move_jet_lights,
                ),
            )
                .chain(),
        );
}

/// A rift starts to open for a transport that goes through `secs_left` from now, at most
/// [`OPENING_SECS`], or for a ship that started its warp beacon. Once per warp.
#[derive(Message, Debug, Clone, Copy)]
pub struct RiftOpens {
    /// The rift that opens: gone once something went through, or once it closed again.
    pub rift: Entity,
    pub secs_left: f32,
}

/// Something goes through a rift: shown from now on, once.
#[derive(Message, Debug, Clone, Copy)]
pub struct RiftPassed {
    pub at: Vec2,
    pub traveller: WarpTraveller,
}

/// What goes through a warp.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WarpTraveller {
    ArrivingTransport,
    LeavingTransport,
    LeavingShip,
    Guard,
}

impl WarpTraveller {
    fn light(self) -> LinearRgba {
        match self {
            Self::ArrivingTransport | Self::LeavingTransport | Self::LeavingShip => TRANSPORT_LIGHT,
            Self::Guard => GUARD_LIGHT.to_linear(),
        }
    }

    /// How far (m) from its middle the rift bends space.
    fn reach(self) -> f32 {
        match self {
            Self::ArrivingTransport | Self::LeavingTransport => TRANSPORT_REACH,
            Self::LeavingShip => SHIP_REACH,
            Self::Guard => GUARD_REACH,
        }
    }

    /// How long (s) after the hull the rift still shows another place. One that comes out is
    /// soon seen clearly; behind one that is gone it stays while the jet shoots.
    fn hole_secs(self) -> f32 {
        match self {
            Self::ArrivingTransport => 0.45,
            Self::LeavingTransport => 1.5,
            Self::LeavingShip => 0.7,
            Self::Guard => 0.35,
        }
    }
}

/// A rift in space, and what goes through it.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Rift {
    traveller: WarpTraveller,
    /// Where the hull is as it comes out, or goes in.
    at: Vec2,
    /// The way the hull flies.
    direction: Dir2,
    /// About half the size (m) of the rift.
    half_size: Vec2,
    /// How far (m) ahead of `at` its middle is.
    ahead: f32,
    /// How far (m) behind `at` the hull's wake starts, if it leaves one.
    wake: Option<f32>,
    /// How long (s) before the hull it starts to open.
    opening_secs: f32,
    /// Makes it ragged in its own way, the same for all players.
    seed: u32,
}

impl Rift {
    /// Where a transport comes out at `beacon`, from the edge.
    fn arrival(
        beacon: Vec2,
        direction: Dir2,
        config: &TransportConfig,
        arena: &ArenaConfig,
    ) -> Self {
        Self {
            traveller: WarpTraveller::ArrivingTransport,
            at: beacon,
            direction,
            half_size: config.half_size * TRANSPORT_RIFT,
            ahead: 0.0,
            wake: Some(
                arena
                    .distance_to_exit(beacon, -direction)
                    .max(config.half_size.y * 2.0),
            ),
            opening_secs: OPENING_SECS,
            seed: place_seed(beacon),
        }
    }

    /// Where a transport leaves over the edge at `at`: ahead of it, so its nose goes in first.
    fn departure(at: Vec2, direction: Dir2, config: &TransportConfig, seed: u32) -> Self {
        Self {
            traveller: WarpTraveller::LeavingTransport,
            at,
            direction,
            half_size: config.half_size * TRANSPORT_RIFT,
            ahead: config.half_size.y,
            wake: None,
            opening_secs: OPENING_SECS,
            seed,
        }
    }

    /// Where a ship leaves with a warp beacon: right where it is.
    fn ship_departure(at: Vec2, direction: Dir2, opening_secs: f32, seed: u32) -> Self {
        Self {
            traveller: WarpTraveller::LeavingShip,
            at,
            direction,
            half_size: SHIP_RIFT,
            ahead: 0.0,
            wake: None,
            opening_secs,
            seed,
        }
    }

    fn guard(at: Vec2, direction: Dir2) -> Self {
        Self {
            traveller: WarpTraveller::Guard,
            at,
            direction,
            half_size: GUARD_HULL * GUARD_RIFT,
            ahead: 0.0,
            wake: None,
            opening_secs: GUARD_OPENING_SECS,
            seed: place_seed(at),
        }
    }

    fn middle(&self) -> Vec2 {
        self.at + self.direction * self.ahead
    }

    /// Local +y along the way the hull flies.
    fn transform(&self) -> Transform {
        Transform::from_translation(self.at.extend(WARP_Z))
            .with_rotation(Quat::from_rotation_z(Vec2::Y.angle_to(*self.direction)))
    }

    /// A panel over all the warp bends, its UVs the local position (m).
    fn panel(&self) -> Mesh {
        let reach = self.traveller.reach();
        let area = Rect::new(
            -reach,
            (self.ahead - reach).min(-self.wake.unwrap_or(0.0)),
            reach,
            self.ahead + reach,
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

    fn params(&self, age: f32, seconds: f32) -> WarpParams {
        WarpParams {
            light: self.traveller.light().to_vec3(),
            age,
            rift: self.half_size,
            rift_at: self.ahead,
            wake_from: self.wake.map_or(self.ahead, |wake| -wake),
            reach: self.traveller.reach(),
            opening_secs: self.opening_secs,
            hole_secs: self.traveller.hole_secs(),
            seconds,
            seed: (self.seed % 251) as f32,
        }
    }
}

/// A seed from a replicated place, which is the same for all players (an `Entity` isn't).
fn place_seed(place: Vec2) -> u32 {
    let mixed = place.x.to_bits() ^ place.y.to_bits().rotate_left(16);
    let mixed = (mixed ^ (mixed >> 15)).wrapping_mul(0x2c1b_3c6d);
    mixed ^ (mixed >> 13)
}

/// A rift opening for this transport or ship.
#[derive(Component)]
#[require(DespawnOnExit<GameState> = DespawnOnExit(GameState::Match))]
struct OpeningRift {
    traveller: Entity,
    rift: Rift,
    /// How long (s) before the hull it is.
    secs_left: f32,
}

/// A rift a hull goes or went through.
#[derive(Component)]
#[require(DespawnOnExit<GameState> = DespawnOnExit(GameState::Match))]
struct PassedRift {
    rift: Rift,
    /// Since the hull went through (s); negative while a Guard's still opens.
    age: f32,
}

/// A rift closing again as the call it opened for was blocked, or its ship was destroyed.
#[derive(Component)]
#[require(DespawnOnExit<GameState> = DespawnOnExit(GameState::Match))]
struct BlockedRift {
    rift: Rift,
    /// How long (s) before the hull a rift opened this far.
    secs_left: f32,
}

/// The jet of the [`PassedRift`] it is on, still to come.
#[derive(Component)]
struct JetDue(Timer);

/// A light flying along with a jet's particles, at this velocity (m/s).
#[derive(Component)]
struct JetLight(Vec2);

/// A transport's hull while it goes through a rift, drawn in place of the transport.
#[derive(Component)]
#[require(DespawnOnExit<GameState> = DespawnOnExit(GameState::Match))]
struct PassingHull {
    rift: Rift,
    age: f32,
}

/// How far a transport has come out of its warp, as shown. It warps in once, so a rollback
/// can't show it again.
#[derive(Component)]
enum HullArrival {
    /// Not there yet: not drawn.
    Due,
    /// A [`PassingHull`] stands in for it.
    Passing(Timer),
    Arrived,
}

/// Marks a `WarpOut` or `GuardArrival` that has been shown.
#[derive(Component)]
struct Shown;

/// What it takes to show something going through a rift.
#[derive(bevy::ecs::system::SystemParam)]
struct WarpEffects<'w, 's> {
    commands: Commands<'w, 's>,
    meshes: ResMut<'w, Assets<Mesh>>,
    materials: ResMut<'w, Assets<WarpMaterial>>,
    dust: Res<'w, ExplosionAssets>,
    models: Res<'w, Models>,
    passed: MessageWriter<'w, RiftPassed>,
    time: Res<'w, Time>,
}

impl WarpEffects<'_, '_> {
    fn pass_through(&mut self, rift: Rift) {
        let traveller = rift.traveller;
        self.passed.write(RiftPassed {
            at: rift.at,
            traveller,
        });
        let age = match traveller {
            WarpTraveller::ArrivingTransport
            | WarpTraveller::LeavingTransport
            | WarpTraveller::LeavingShip => 0.0,
            // Its rift only opens now, as nobody knew of it before.
            WarpTraveller::Guard => -GUARD_OPENING_SECS,
        };
        let params = rift.params(age, self.time.elapsed_secs_wrapped());
        let mut passed = self.commands.spawn((
            Name::new("Passed rift"),
            PassedRift { rift, age },
            Mesh3d(self.meshes.add(rift.panel())),
            MeshMaterial3d(self.materials.add(WarpMaterial { params })),
            rift.transform(),
        ));
        let dust_blast = match traveller {
            WarpTraveller::ArrivingTransport => Some(TRANSPORT_DUST_BLAST),
            WarpTraveller::LeavingTransport => {
                let timer = Timer::from_seconds(JET_DELAY_SECS, TimerMode::Once);
                passed.insert(JetDue(timer));
                None
            }
            WarpTraveller::LeavingShip => Some(SHIP_DUST_BLAST),
            WarpTraveller::Guard => Some(GUARD_DUST_BLAST),
        };
        self.commands.spawn((
            Name::new("Warp flash"),
            LightPool {
                radius: traveller.reach() * FLASH_REACH,
                brightness: FLASH_BRIGHTNESS,
                color: traveller.light(),
            },
            FadingFlash {
                peak: FLASH_BRIGHTNESS,
                age: 0.0,
                duration: FLASH_SECS,
            },
            Transform::from_translation(rift.middle().extend(WARP_Z)),
            ExpiresAfter(Timer::from_seconds(FLASH_SECS, TimerMode::Once)),
        ));
        // Where the hull is, and along its wake.
        if let Some(blast) = dust_blast {
            for index in 0..=(rift.wake.unwrap_or(0.0) / DUST_SPACING) as u32 {
                spawn_blast_dust(
                    &mut self.commands,
                    &self.dust,
                    rift.at - rift.direction * index as f32 * DUST_SPACING,
                    blast,
                    rift.seed.rotate_left(index * 5),
                );
            }
        }
        match traveller {
            WarpTraveller::ArrivingTransport | WarpTraveller::LeavingTransport => {
                let hull = PassingHull { rift, age: 0.0 };
                let transform = hull.transform();
                let mut hull = self
                    .commands
                    .spawn((Name::new("Passing hull"), hull, transform));
                self.models
                    .insert_visuals(Model::Transport, &mut hull, None);
            }
            // Gone as the rift opens wide: the sim no longer has it there.
            WarpTraveller::LeavingShip => {}
            // Under way at once, like any ship.
            WarpTraveller::Guard => {}
        }
    }
}

/// Draws a transport once it has warped in, through its rift. One already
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
                        let rift = Rift::arrival(
                            transport.beacon,
                            direction.unwrap_or(Dir2::Y),
                            &config,
                            &arena,
                        );
                        effects.pass_through(rift);
                        *arrival = HullArrival::Passing(Timer::from_seconds(
                            PASSAGE_SECS,
                            TimerMode::Once,
                        ));
                    }
                    HullArrival::Passing(timer) => {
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
    opening: Query<&OpeningRift>,
    config: Res<TransportConfig>,
    item_config: Res<ItemConfig>,
    mut effects: WarpEffects,
) {
    for (entity, warp, position) in &warps {
        effects.commands.entity(entity).insert(Shown);
        // It stays the rift that opened for it.
        let leaving = match warp.traveller {
            WarpOutTraveller::Transport => WarpTraveller::LeavingTransport,
            WarpOutTraveller::Ship => WarpTraveller::LeavingShip,
        };
        let seed = opening
            .iter()
            .map(|opening| opening.rift)
            .filter(|rift| {
                rift.traveller == leaving && rift.at.distance(position.0) < leaving.reach()
            })
            .min_by(|a, b| {
                let distance = |rift: &Rift| rift.at.distance_squared(position.0);
                distance(a).total_cmp(&distance(b))
            })
            .map_or_else(|| place_seed(position.0), |rift| rift.seed);
        let rift = match warp.traveller {
            WarpOutTraveller::Transport => {
                Rift::departure(position.0, warp.direction, &config, seed)
            }
            WarpOutTraveller::Ship => {
                let opening_secs = warp_beacon_secs(&item_config);
                Rift::ship_departure(position.0, warp.direction, opening_secs, seed)
            }
        };
        effects.pass_through(rift);
    }
}

fn show_guard_arrivals(
    arrivals: Query<(Entity, &GuardArrival), Without<Shown>>,
    mut effects: WarpEffects,
) {
    for (entity, arrival) in &arrivals {
        effects.commands.entity(entity).insert(Shown);
        for &ship in &arrival.ships {
            effects.pass_through(Rift::guard(ship, arrival.inward));
        }
    }
}

/// The rift a transport goes through within [`OPENING_SECS`], if any, and how many seconds are
/// left.
fn next_rift(
    transport: &Transport,
    position: Vec2,
    velocity: Vec2,
    tick: SimTick,
    config: &TransportConfig,
    arena: &ArenaConfig,
) -> Option<(Rift, f32)> {
    let (rift, secs_left) = match transport.state {
        TransportState::WarpingIn { lane, warp_tick } => {
            let direction = Dir2::new(lane.direction()).ok()?;
            let ticks_left = warp_tick.saturating_sub(tick.0) as f32;
            (
                Rift::arrival(transport.beacon, direction, config, arena),
                ticks_left / TICK_HZ as f32,
            )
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
            let at = position + direction * distance;
            let seed = place_seed(transport.beacon);
            (
                Rift::departure(at, direction, config, seed),
                distance / speed,
            )
        }
        TransportState::Aborted { .. }
        | TransportState::Waiting { .. }
        | TransportState::Docking { .. }
        | TransportState::Berthing { .. } => return None,
    };
    (secs_left < OPENING_SECS).then_some((rift, secs_left))
}

fn warp_beacon_secs(config: &ItemConfig) -> f32 {
    config.ticks_to_use(ItemKind::WarpBeacon) as f32 / TICK_HZ as f32
}

/// The rift around a ship that uses a warp beacon, and how many seconds are left. Then it waits for
/// the authority to take the ship out.
fn rift_around_ship(
    item_use: &ItemUse,
    position: Vec2,
    nose: Vec2,
    tick: SimTick,
    config: &ItemConfig,
) -> Option<(Rift, f32)> {
    let ItemUse::Using {
        kind: ItemKind::WarpBeacon,
        done_tick,
    } = *item_use
    else {
        return None;
    };
    let direction = Dir2::new(nose).ok()?;
    // The ship moves on, so the seed is when it leaves, not where.
    let rift = Rift::ship_departure(
        position,
        direction,
        warp_beacon_secs(config),
        done_tick as u32,
    );
    let secs_left = done_tick.saturating_sub(tick.0) as f32 / TICK_HZ as f32;
    Some((rift, secs_left))
}

#[allow(clippy::too_many_arguments)]
fn open_rifts(
    time: Res<Time>,
    tick: Res<SimTick>,
    config: Res<TransportConfig>,
    item_config: Res<ItemConfig>,
    arena: Res<ArenaConfig>,
    transports: Query<(
        Entity,
        &Transport,
        &Position,
        &LinearVelocity,
        Option<&HullArrival>,
    )>,
    ships: Query<
        (Entity, &ItemUse, &Transform, Option<&ShipInactive>),
        (With<Ship>, Without<OpeningRift>),
    >,
    mut opening_rifts: Query<(
        Entity,
        &mut OpeningRift,
        &mut Transform,
        &MeshMaterial3d<WarpMaterial>,
    )>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<WarpMaterial>>,
    mut opens: MessageWriter<RiftOpens>,
    mut commands: Commands,
) {
    let of_transports =
        transports
            .iter()
            .filter_map(|(entity, transport, position, velocity, _)| {
                let (rift, secs_left) =
                    next_rift(transport, position.0, velocity.0, *tick, &config, &arena)?;
                Some((entity, rift, secs_left))
            });
    // Where the ship is drawn, so the rift stays around its hull.
    let of_ships = ships
        .iter()
        .filter(|(.., inactive)| inactive.is_none())
        .filter_map(|(entity, item_use, transform, _)| {
            let position = transform.translation.truncate();
            let nose = transform.local_y().truncate();
            let (rift, secs_left) =
                rift_around_ship(item_use, position, nose, *tick, &item_config)?;
            Some((entity, rift, secs_left))
        });
    let next_rifts: Vec<_> = of_transports.chain(of_ships).collect();

    for (entity, opening, _, _) in &opening_rifts {
        if next_rifts
            .iter()
            .any(|(traveller, ..)| *traveller == opening.traveller)
        {
            continue;
        }
        let (is_off, is_awaited) =
            if let Ok((_, transport, .., arrival)) = transports.get(opening.traveller) {
                (
                    matches!(transport.state, TransportState::Aborted { .. }),
                    // Predicted to be there, but not confirmed yet: the rift waits for it.
                    transport.state.is_materialised() && matches!(arrival, Some(HullArrival::Due)),
                )
            } else if let Ok((.., inactive)) = ships.get(opening.traveller) {
                let has_left = matches!(inactive, Some(ShipInactive::Extracted { .. }));
                (!has_left, false)
            } else {
                (false, false)
            };
        if is_off {
            commands
                .entity(entity)
                .remove::<OpeningRift>()
                .insert(BlockedRift {
                    rift: opening.rift,
                    secs_left: opening.secs_left,
                });
        } else if !is_awaited {
            commands.entity(entity).despawn();
        }
    }

    for (traveller, rift, secs_left) in next_rifts {
        let params = rift.params(-secs_left, time.elapsed_secs_wrapped());
        let shown = opening_rifts
            .iter_mut()
            .find(|(_, opening, _, _)| opening.traveller == traveller);
        if let Some((_, mut opening, mut transform, material)) = shown {
            opening.rift = rift;
            opening.secs_left = secs_left;
            *transform = rift.transform();
            if let Some(mut material) = materials.get_mut(&material.0) {
                material.params = params;
            }
        } else {
            let opening = commands.spawn((
                Name::new("Opening rift"),
                OpeningRift {
                    traveller,
                    rift,
                    secs_left,
                },
                Mesh3d(meshes.add(rift.panel())),
                MeshMaterial3d(materials.add(WarpMaterial { params })),
                rift.transform(),
            ));
            opens.write(RiftOpens {
                rift: opening.id(),
                secs_left,
            });
        }
    }
}

fn close_rifts(
    time: Res<Time>,
    mut rifts: Query<(Entity, &mut PassedRift, &MeshMaterial3d<WarpMaterial>)>,
    mut materials: ResMut<Assets<WarpMaterial>>,
    mut commands: Commands,
) {
    for (entity, mut passed, material) in &mut rifts {
        if let Some(mut material) = materials.get_mut(&material.0) {
            material.params = passed.rift.params(passed.age, time.elapsed_secs_wrapped());
        }
        if passed.age > CLOSING_SECS {
            commands.entity(entity).despawn();
        }
        passed.age += time.delta_secs();
    }
}

fn close_blocked_rifts(
    time: Res<Time>,
    mut rifts: Query<(Entity, &mut BlockedRift, &MeshMaterial3d<WarpMaterial>)>,
    mut materials: ResMut<Assets<WarpMaterial>>,
    mut commands: Commands,
) {
    for (entity, mut blocked, material) in &mut rifts {
        blocked.secs_left += time.delta_secs() * BLOCKED_CLOSING_SPEED;
        if blocked.secs_left >= blocked.rift.opening_secs {
            commands.entity(entity).despawn();
            continue;
        }
        if let Some(mut material) = materials.get_mut(&material.0) {
            material.params = blocked
                .rift
                .params(-blocked.secs_left, time.elapsed_secs_wrapped());
        }
    }
}

impl PassingHull {
    /// It rushes up out of the depth of the rift and slows down, or dives into it faster and
    /// faster.
    fn transform(&self) -> Transform {
        let progress = (self.age / PASSAGE_SECS).min(1.0);
        let (deep, deep_place) = match self.rift.traveller {
            WarpTraveller::ArrivingTransport | WarpTraveller::Guard => (
                (1.0 - progress).powi(3),
                self.rift.middle() - self.rift.direction * self.rift.half_size.y * 0.5,
            ),
            WarpTraveller::LeavingTransport | WarpTraveller::LeavingShip => {
                (progress.powi(2), self.rift.middle())
            }
        };
        let scale = Vec2::ONE.lerp(DEEP_SCALE, deep);
        self.rift
            .transform()
            .with_translation(self.rift.at.lerp(deep_place, deep).extend(-DEPTH * deep))
            .with_scale(scale.extend(1.0))
    }
}

fn move_passing_hulls(
    time: Res<Time>,
    mut hulls: Query<(Entity, &mut PassingHull, &mut Transform)>,
    mut commands: Commands,
) {
    for (entity, mut hull, mut transform) in &mut hulls {
        *transform = hull.transform();
        if hull.age >= PASSAGE_SECS {
            commands.entity(entity).despawn();
        }
        hull.age += time.delta_secs();
    }
}

#[derive(Resource)]
struct JetEffect {
    effect: Handle<EffectAsset>,
    /// The media grid, which it reads.
    light: Vec<Handle<Image>>,
}

impl FromWorld for JetEffect {
    fn from_world(world: &mut World) -> Self {
        Self {
            effect: world
                .resource_mut::<Assets<EffectAsset>>()
                .add(jet_effect()),
            light: vec![world.resource::<MediaGrid>().light.clone()],
        }
    }
}

/// Glowing streaks shot along the effect's -y, against the way the transport left. They
/// shorten as they slow down, and burn out.
fn jet_effect() -> EffectAsset {
    let writer = ExprWriter::new();
    let light_view = writer.prop(writer.add_property(LIGHT_VIEW_PROPERTY, 0.0.into()));
    let init_light_view = SetAttributeModifier::new(Attribute::F32_1, light_view.expr());
    let covered = CoveredOutOfSight {
        light_view: writer.attr(Attribute::F32_1).expr(),
    };
    let random = || writer.rand(ScalarType::Float);
    let centred = || random() - writer.lit(0.5);

    let init_position = SetAttributeModifier::new(
        Attribute::POSITION,
        (centred() * writer.lit(3.0))
            .vec3(centred() * writer.lit(5.0), writer.lit(0.0))
            .expr(),
    );
    // Few are fast, so it is dense at the rift and frays far out. The sum of two randoms
    // keeps most of them near the middle.
    let speed =
        writer.lit(JET_SPEED_MIN) + random() * random() * writer.lit(JET_SPEED_MAX - JET_SPEED_MIN);
    let sideways = (centred() + centred()) * writer.lit(JET_SPREAD);
    let upwards = centred() * writer.lit(JET_SPREAD * 0.3);
    let init_velocity = SetAttributeModifier::new(
        Attribute::VELOCITY,
        (sideways.vec3(writer.lit(-1.0), upwards) * speed).expr(),
    );
    let init_age = SetAttributeModifier::new(Attribute::AGE, writer.lit(0.0).expr());
    let init_lifetime = SetAttributeModifier::new(
        Attribute::LIFETIME,
        (writer.lit(JET_LIFETIME_MIN)
            + random() * random() * writer.lit(JET_LIFETIME_MAX - JET_LIFETIME_MIN))
        .expr(),
    );
    // F32_0: its width.
    let init_width = SetAttributeModifier::new(
        Attribute::F32_0,
        (writer.lit(0.06) + random() * random() * writer.lit(0.12)).expr(),
    );
    let update_drag = LinearDragModifier::new(writer.lit(JET_DRAG).expr());
    let width = writer.attr(Attribute::F32_0);
    let length = writer.attr(Attribute::VELOCITY).length() * writer.lit(0.035) + width.clone();
    let update_size = SetAttributeModifier::new(Attribute::SIZE2, length.vec2(width).expr());

    let burning_out = Gradient::new()
        .with_key(0.0, Vec4::new(2.0, 2.4, 7.0, 1.0))
        .with_key(0.12, Vec4::new(1.3, 1.6, 6.5, 1.0))
        .with_key(0.45, Vec4::new(1.4, 1.2, 6.0, 1.0))
        .with_key(0.8, Vec4::new(1.1, 0.45, 2.8, 1.0))
        .with_key(1.0, Vec4::new(0.0, 0.0, 0.0, 0.0));

    let mut module = writer.finish();
    for (name, dimension) in BLAST_DUST_TEXTURE_SLOTS {
        module.add_texture_slot(name, dimension);
    }
    EffectAsset::new(
        2048,
        SpawnerSettings::once(JET_PARTICLES.into()).with_spawn_duration(JET_SECS.into()),
        module,
    )
    .with_name("warp jet")
    .with_alpha_mode(bevy_hanabi::AlphaMode::Add)
    .init(init_position)
    .init(init_velocity)
    .init(init_age)
    .init(init_lifetime)
    .init(init_width)
    .init(init_light_view)
    .update(update_drag)
    .update(update_size)
    .render(ColorOverLifetimeModifier::new(burning_out))
    .render(covered)
    .render(OrientModifier::new(OrientMode::AlongVelocity))
}

/// Only for show: the sim knows nothing of a jet.
fn shoot_jets(
    time: Res<Time>,
    jet: Res<JetEffect>,
    mut rifts: Query<(Entity, &PassedRift, &mut JetDue)>,
    mut commands: Commands,
) {
    for (entity, PassedRift { rift, .. }, mut due) in &mut rifts {
        if !due.0.tick(time.delta()).is_finished() {
            continue;
        }
        commands.entity(entity).remove::<JetDue>();
        let transform = rift
            .transform()
            .with_translation(rift.middle().extend(JET_Z));
        commands.spawn((
            Name::new("Warp jet"),
            ParticleEffect {
                handle: jet.effect.clone(),
                prng_seed: Some(rift.seed),
            },
            InEachView,
            EffectProperties::default(),
            EffectMaterial {
                images: jet.light.clone(),
            },
            transform,
            ExpiresAfter(Timer::from_seconds(
                JET_SECS + JET_LIFETIME_MAX,
                TimerMode::Once,
            )),
        ));
        for speed in JET_LIGHT_SPEEDS {
            commands.spawn((
                Name::new("Warp jet light"),
                JetLight(-rift.direction * speed),
                LightPool {
                    radius: JET_LIGHT_RADIUS,
                    brightness: JET_LIGHT_BRIGHTNESS,
                    color: rift.traveller.light(),
                },
                FadingFlash {
                    peak: JET_LIGHT_BRIGHTNESS,
                    age: 0.0,
                    duration: JET_LIGHT_SECS,
                },
                transform,
                ExpiresAfter(Timer::from_seconds(JET_LIGHT_SECS, TimerMode::Once)),
            ));
        }
    }
}

/// They slow down like the particles.
fn move_jet_lights(time: Res<Time>, mut lights: Query<(&mut JetLight, &mut Transform)>) {
    let delta = time.delta_secs();
    for (mut light, mut transform) in &mut lights {
        transform.translation += (light.0 * delta).extend(0.0);
        light.0 *= (-JET_DRAG * delta).exp();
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
    fn a_rift_opens_before_a_transport_leaves_over_the_edge() {
        let config = TransportConfig::default();
        let arena = ArenaConfig::default();
        let edge = arena.distance_to_exit(Vec2::ZERO, Dir2::Y);
        let velocity = Vec2::Y * 5.0;
        let opens = |state, y| {
            let next = next_rift(
                &transport(state),
                Vec2::Y * y,
                velocity,
                SimTick(0),
                &config,
                &arena,
            );
            next.map(|(rift, secs_left)| (secs_left, rift.at.y))
        };
        let leaving = TransportState::LeavingEmpty {
            course: Course::Heading(Dir2::Y),
        };
        assert!(opens(leaving, edge - 5.0 * OPENING_SECS - 1.0).is_none());
        let (secs_left, at) = opens(leaving, edge - 5.0).unwrap();
        assert!((secs_left - 1.0).abs() < 0.01, "{secs_left} s left");
        assert!(
            (at - edge).abs() < 0.01,
            "opens at {at}, the edge is at {edge}"
        );
        // Past the edge it is about to go, wherever it is.
        assert_eq!(opens(leaving, edge + 0.5), Some((0.0, edge + 0.5)));
        let waiting = TransportState::Waiting { departs_tick: 100 };
        assert!(opens(waiting, edge - 5.0).is_none());
    }

    #[test]
    fn a_rift_opens_around_a_ship_only_for_a_warp_beacon() {
        let config = ItemConfig::default();
        let ticks = u64::from(config.warp_beacon_ticks);
        let secs_left = |kind, tick| {
            let item_use = ItemUse::Using {
                kind,
                done_tick: ticks,
            };
            rift_around_ship(&item_use, Vec2::ZERO, Vec2::X, SimTick(tick), &config)
                .map(|(_, secs_left)| secs_left)
        };
        let all = warp_beacon_secs(&config);
        assert_eq!(secs_left(ItemKind::WarpBeacon, 0), Some(all));
        assert_eq!(secs_left(ItemKind::WarpBeacon, ticks / 2), Some(all / 2.0));
        assert_eq!(
            secs_left(ItemKind::WarpBeacon, ticks + 9),
            Some(0.0),
            "until the server takes the ship out"
        );
        assert_eq!(secs_left(ItemKind::RepairKit, 0), None);
    }

    /// An arriving hull ends up as the transport it stands in for, and a leaving one starts
    /// as it, so neither jumps.
    #[test]
    fn a_passing_hull_meets_the_transport() {
        let config = TransportConfig::default();
        let at = Vec2::new(12.0, -7.0);
        let arrival = Rift::arrival(at, Dir2::X, &config, &ArenaConfig::default());
        let departure = Rift::departure(at, Dir2::X, &config, 0);
        for (rift, age) in [(arrival, PASSAGE_SECS), (departure, 0.0)] {
            let transform = PassingHull { rift, age }.transform();
            assert!(transform.translation.truncate().distance(at) < 1e-3);
            assert!(transform.scale.distance(Vec3::ONE) < 1e-3);
        }
    }
}
