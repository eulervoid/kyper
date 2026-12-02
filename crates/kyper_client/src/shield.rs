//! Shield effects, on ships and transports alike: where a shot strikes the shield, the part
//! of its outline it hit lights up briefly; other hits (rock bumps, blasts) shimmer faintly
//! all around; a burst when it breaks. Presentation only.
//!
//! The remaining charge shows in how the shield takes a hit, not in a bar: a strong shield
//! answers with a small, bright, crisp flare, a weak one with a longer, dimmer, flickering
//! arc and more sparks (`crate::hit`), and a nearly empty one crackles now and then between
//! hits. A transport's shield is a rounded box hugging its long hull; its break is bigger.
//!
//! Triggered by the replicated `Shield` state and the `ProjectileHit`s the authoritative
//! sim leaves, not by the sim's `ShieldBroken` message, which can be emitted again during a
//! rollback. A network client follows the server's confirmed charge, not its predicted one:
//! a rollback correction can lower the predicted charge again for a hit already shown. The
//! strikes come from the server too, so the ring, the sound and the strike stay together.
//! The charge last shown is kept per shielded entity.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use avian2d::prelude::Position;
use bevy::{asset::RenderAssetUsages, diagnostic::FrameCount, mesh::PrimitiveTopology, prelude::*};
use kyper_sim::prelude::*;
use lightyear::prelude::ConfirmedHistory;

use crate::explosion::{ExpiresAfter, FadingFlash, xorshift};
use crate::hit::{HitAssets, spawn_shield_sparks};
use crate::laser::LaserTargets;
use crate::lighting::{
    LightPool, SceneBuffers, SceneMaterial, SightFog, additive_glow, scene_material,
};

const SHIMMER_SECS: f32 = 0.25;
/// A drop in charge smaller than this, on a shield a mining laser burns, is the laser's
/// wear: a few ticks' worth, as an update from the server can bring several at once. A hit
/// by anything else is bigger.
const LASER_WEAR_PER_UPDATE: f32 = 2.0;
const SHIMMER_COLOR: LinearRgba = LinearRgba::rgb(0.25, 0.65, 1.0);
/// Thickness (m) of the band a shimmer or burst lights up all around.
const RING_WIDTH: f32 = 0.22;
const STRIKE_COLOR: LinearRgba = LinearRgba::rgb(1.2, 3.2, 5.0);
/// A strike on a full shield and on a nearly empty one: half its length along the outline
/// (m), its thickness in the middle (m), its brightness, how long it shows (s) and how much
/// it flickers (0: steady, 1: flickers out entirely). In between, it blends.
const STRIKE_FULL: StrikeLook = StrikeLook {
    half_length: 0.9,
    width: 0.26,
    brightness: 1.0,
    secs: 0.2,
    flicker: 0.0,
};
const STRIKE_EMPTY: StrikeLook = StrikeLook {
    half_length: 2.4,
    width: 0.42,
    brightness: 0.45,
    secs: 0.45,
    flicker: 0.8,
};
/// How often (Hz) a flickering strike or crackle changes brightness.
const FLICKER_HZ: f32 = 28.0;
/// Below this share of its charge a shield crackles between hits, more often the emptier
/// it is, up to `CRACKLE_RATE` crackles a second.
const CRACKLE_BELOW: f32 = 0.35;
const CRACKLE_RATE: f32 = 4.0;
const CRACKLE_LOOK: StrikeLook = StrikeLook {
    half_length: 0.7,
    width: 0.18,
    brightness: 0.4,
    secs: 0.12,
    flicker: 1.0,
};
const BURST_COLOR: LinearRgba = LinearRgba::rgb(2.0, 5.0, 8.0);
/// A ship's burst grows to 2.5 times the shield's size over half a second; a transport's,
/// round a far bigger outline, grows less but is brighter, lasts longer, throws sparks all
/// round and flashes the light field.
const SHIP_BURST: Burst = Burst {
    growth: 2.5,
    secs: 0.5,
    brightness: 1.0,
    sparks: 0,
    flash: 0.0,
};
const TRANSPORT_BURST: Burst = Burst {
    growth: 1.6,
    secs: 0.9,
    brightness: 1.8,
    sparks: 14,
    flash: 3.0,
};
const BURST_FLASH_REACH: f32 = 14.0;

pub fn plugin(app: &mut App) {
    app.add_message::<ShieldImpact>().add_systems(
        Update,
        (
            detect_shield_impacts,
            show_shield_impacts,
            show_shield_strikes,
            crackle_weak_shields,
            fade_shield_effects,
        )
            .chain(),
    );
}

/// A visible change of a shield, derived from its replicated state.
#[derive(Message, Clone, Copy, Debug)]
pub enum ShieldImpact {
    Hit { entity: Entity },
    Break { entity: Entity },
}

/// The shield charge the client last showed for a ship or transport.
#[derive(Component)]
struct ShownCharge(f32);

/// The outline a shield's effects are drawn on, in the shielded entity's local space: the
/// points `radius` out from a rectangle with half size `core` round `centre`, at height
/// `z`. Round a short ship that is a circle; round a long ship or a transport's long hull,
/// a rounded box hugging it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ShieldOutline {
    centre: Vec2,
    core: Vec2,
    radius: f32,
    z: f32,
}

/// One stretch of a [`ShieldOutline`], walked anticlockwise.
enum Piece {
    Side {
        start: Vec2,
        end: Vec2,
    },
    /// A quarter circle round `centre`, from `start_angle` (rad).
    Corner {
        centre: Vec2,
        start_angle: f32,
    },
}

impl ShieldOutline {
    /// Round a ship 1.8 m out from its centre. Above the hull and turret.
    #[cfg(test)]
    pub(crate) const SHIP: Self = Self {
        centre: Vec2::ZERO,
        core: Vec2::ZERO,
        radius: 1.8,
        z: 0.5,
    };
    /// How far (m) a ship's shield stands off its modules' sides, and off its bow and
    /// stern.
    const SHIP_SIDE_MARGIN: f32 = 0.6;
    const SHIP_END_MARGIN: f32 = 0.4;
    const SHIP_Z: f32 = 0.5;

    /// Round a ship's modules: as wide as the widest, stretched along the spine.
    pub(crate) fn ship(stats: &ShipStats) -> Self {
        let bounds = stats.bounds();
        let half = bounds.half_size();
        let radius = half.x + Self::SHIP_SIDE_MARGIN;
        let reach = half.y + Self::SHIP_END_MARGIN;
        Self {
            centre: bounds.center(),
            core: Vec2::new(0.0, (reach - radius).max(0.0)),
            radius,
            z: Self::SHIP_Z,
        }
    }
    /// Corner radius (m) of a transport's shield, and how far (m) it stands off the hull's
    /// sides and ends.
    const TRANSPORT_CORNER: f32 = 2.0;
    const TRANSPORT_MARGIN: f32 = 0.8;

    pub(crate) fn transport(config: &TransportConfig) -> Self {
        let extent = config.half_size + Vec2::splat(Self::TRANSPORT_MARGIN);
        Self {
            centre: Vec2::ZERO,
            core: (extent - Vec2::splat(Self::TRANSPORT_CORNER)).max(Vec2::ZERO),
            radius: Self::TRANSPORT_CORNER,
            z: 1.2,
        }
    }

    /// The outline of a ship's shield, by its modules; without them, a transport's (the
    /// only other shielded body).
    pub(crate) fn of(ship: Option<&ShipStats>, transports: &TransportConfig) -> Self {
        match ship {
            Some(stats) => Self::ship(stats),
            None => Self::transport(transports),
        }
    }

    /// Negative inside, positive outside: the distance (m) from the outline.
    fn signed_distance(&self, point: Vec2) -> f32 {
        let beyond = (point - self.centre).abs() - self.core;
        beyond.max(Vec2::ZERO).length() + beyond.max_element().min(0.0) - self.radius
    }

    /// Where a shot that reached `point` (local) flying along `direction` (local, unit)
    /// crossed the outline on its way in. `point` itself if it is not inside.
    fn entry(&self, point: Vec2, direction: Vec2) -> Vec2 {
        if self.signed_distance(point) >= 0.0 {
            return point;
        }
        // The outline is convex: going back along the shot, it is crossed exactly once.
        let (mut inside, mut outside) = (
            0.0,
            2.0 * (self.centre.length() + self.core.length() + self.radius),
        );
        for _ in 0..24 {
            let middle = (inside + outside) * 0.5;
            if self.signed_distance(point - direction * middle) < 0.0 {
                inside = middle;
            } else {
                outside = middle;
            }
        }
        point - direction * outside
    }

    fn pieces(&self) -> [Piece; 8] {
        let Vec2 { x, y } = self.core;
        let r = self.radius;
        let pieces = [
            Piece::Side {
                start: Vec2::new(x + r, -y),
                end: Vec2::new(x + r, y),
            },
            Piece::Corner {
                centre: Vec2::new(x, y),
                start_angle: 0.0,
            },
            Piece::Side {
                start: Vec2::new(x, y + r),
                end: Vec2::new(-x, y + r),
            },
            Piece::Corner {
                centre: Vec2::new(-x, y),
                start_angle: FRAC_PI_2,
            },
            Piece::Side {
                start: Vec2::new(-x - r, y),
                end: Vec2::new(-x - r, -y),
            },
            Piece::Corner {
                centre: Vec2::new(-x, -y),
                start_angle: PI,
            },
            Piece::Side {
                start: Vec2::new(-x, -y - r),
                end: Vec2::new(x, -y - r),
            },
            Piece::Corner {
                centre: Vec2::new(x, -y),
                start_angle: 3.0 * FRAC_PI_2,
            },
        ];
        pieces.map(|piece| piece.moved(self.centre))
    }

    fn perimeter(&self) -> f32 {
        4.0 * (self.core.x + self.core.y) + TAU * self.radius
    }

    /// The point `along` metres round the outline, and the outward normal there.
    fn at(&self, along: f32) -> (Vec2, Vec2) {
        let mut along = along.rem_euclid(self.perimeter());
        let pieces = self.pieces();
        for piece in &pieces {
            let length = piece.length(self.radius);
            if length > 0.0 && along <= length {
                return piece.at(along, self.radius);
            }
            along -= length;
        }
        pieces[0].at(0.0, self.radius)
    }

    /// How far round the outline (m) its point closest to `point` (local) is.
    fn along(&self, point: Vec2) -> f32 {
        let mut offset = 0.0;
        let mut closest = (f32::INFINITY, 0.0);
        for piece in self.pieces() {
            let (along, distance) = piece.closest(point, self.radius);
            if distance < closest.0 {
                closest = (distance, offset + along);
            }
            offset += piece.length(self.radius);
        }
        closest.1
    }

    /// A band along the outline, `half_length` (m) either side of `middle` (m round it),
    /// reaching `width` (m) in from it: tapering to nothing at both ends if `taper`.
    fn band_mesh(&self, middle: f32, half_length: f32, width: f32, taper: bool) -> Mesh {
        let segments = ((half_length * 2.0 / 0.12).ceil() as usize).clamp(8, 512);
        let mut positions = Vec::with_capacity((segments + 1) * 2);
        for step in 0..=segments {
            let along = step as f32 / segments as f32 * 2.0 - 1.0;
            let (point, normal) = self.at(middle + along * half_length);
            let thickness = if taper {
                width * (along * FRAC_PI_2).cos()
            } else {
                width
            };
            positions.push((point - normal * thickness).extend(0.0).to_array());
            positions.push(point.extend(0.0).to_array());
        }
        let indices = (0..segments as u32)
            .flat_map(|segment| {
                let (inner, outer, next_inner, next_outer) = (
                    segment * 2,
                    segment * 2 + 1,
                    segment * 2 + 2,
                    segment * 2 + 3,
                );
                [inner, outer, next_outer, inner, next_outer, next_inner]
            })
            .collect();
        let count = positions.len();
        Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 0.0, 1.0]; count])
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0, 0.0]; count])
        .with_inserted_indices(bevy::mesh::Indices::U32(indices))
    }

    /// The whole outline, as a thin band.
    fn ring_mesh(&self) -> Mesh {
        self.band_mesh(0.0, self.perimeter() * 0.5, RING_WIDTH, false)
    }
}

impl Piece {
    fn moved(self, offset: Vec2) -> Self {
        match self {
            Piece::Side { start, end } => Piece::Side {
                start: start + offset,
                end: end + offset,
            },
            Piece::Corner {
                centre,
                start_angle,
            } => Piece::Corner {
                centre: centre + offset,
                start_angle,
            },
        }
    }

    fn length(&self, radius: f32) -> f32 {
        match *self {
            Piece::Side { start, end } => start.distance(end),
            Piece::Corner { .. } => radius * FRAC_PI_2,
        }
    }

    /// The point `along` metres into the piece, and the outward normal there.
    fn at(&self, along: f32, radius: f32) -> (Vec2, Vec2) {
        match *self {
            Piece::Side { start, end } => {
                let direction = (end - start).normalize_or_zero();
                (start + direction * along, -direction.perp())
            }
            Piece::Corner {
                centre,
                start_angle,
            } => {
                let normal = Vec2::from_angle(start_angle + along / radius);
                (centre + normal * radius, normal)
            }
        }
    }

    /// How far into the piece (m) its point closest to `point` is, and how far off that is.
    fn closest(&self, point: Vec2, radius: f32) -> (f32, f32) {
        match *self {
            Piece::Side { start, end } => {
                let direction = (end - start).normalize_or_zero();
                let along = (point - start)
                    .dot(direction)
                    .clamp(0.0, start.distance(end));
                (along, point.distance(start + direction * along))
            }
            Piece::Corner {
                centre,
                start_angle,
            } => {
                let turned = ((point - centre).to_angle() - start_angle + PI).rem_euclid(TAU) - PI;
                let angle = turned.clamp(0.0, FRAC_PI_2);
                (
                    angle * radius,
                    point.distance(centre + Vec2::from_angle(start_angle + angle) * radius),
                )
            }
        }
    }
}

/// Where a shot that hit at `point` (world), flying along `direction`, crossed the shield
/// `outline` of an entity at `position` turned by `rotation` on its way in: where the
/// shield took it.
pub(crate) fn onto_shield(
    point: Vec2,
    direction: Dir2,
    position: Vec2,
    rotation: Quat,
    outline: &ShieldOutline,
) -> Vec2 {
    let to_local = |world: Vec2| (rotation.inverse() * world.extend(0.0)).truncate();
    let local = outline.entry(to_local(point - position), to_local(*direction));
    position + (rotation * local.extend(0.0)).truncate()
}

/// How a strike on the shield shows, by the charge left: see `STRIKE_FULL`.
#[derive(Clone, Copy, Debug)]
struct StrikeLook {
    half_length: f32,
    width: f32,
    brightness: f32,
    secs: f32,
    flicker: f32,
}

impl StrikeLook {
    /// For a shield left with `charge` (share of its maximum).
    fn for_charge(charge: f32) -> Self {
        let weakness = 1.0 - charge.clamp(0.0, 1.0);
        let blend = |full: f32, empty: f32| full + (empty - full) * weakness;
        Self {
            half_length: blend(STRIKE_FULL.half_length, STRIKE_EMPTY.half_length),
            width: blend(STRIKE_FULL.width, STRIKE_EMPTY.width),
            brightness: blend(STRIKE_FULL.brightness, STRIKE_EMPTY.brightness),
            secs: blend(STRIKE_FULL.secs, STRIKE_EMPTY.secs),
            flicker: blend(STRIKE_FULL.flicker, STRIKE_EMPTY.flicker),
        }
    }
}

/// How a shield's break shows: see `SHIP_BURST`.
struct Burst {
    growth: f32,
    secs: f32,
    brightness: f32,
    /// Spark bursts thrown out all round the outline.
    sparks: u32,
    /// Brightness of the flash in the light field (0: none).
    flash: f32,
}

/// A band on a shield that fades out (and, for a burst, grows) over `duration`, flickering
/// by `flicker`. A child of the shielded entity, so it follows it and is hidden with it.
#[derive(Component)]
struct ShieldEffect {
    material: Handle<SceneMaterial>,
    color: LinearRgba,
    age: f32,
    duration: f32,
    growth: f32,
    flicker: f32,
    seed: u32,
}

/// From the confirmed `Shield` where it is predicted (on a network client), otherwise from
/// the `Shield` itself.
fn detect_shield_impacts(
    mut shielded: Query<
        (
            Entity,
            &Shield,
            Option<&ConfirmedHistory<Shield>>,
            Option<&mut ShownCharge>,
        ),
        Or<(Changed<Shield>, Changed<ConfirmedHistory<Shield>>)>,
    >,
    lasers: Res<LaserTargets>,
    mut impacts: MessageWriter<ShieldImpact>,
    mut commands: Commands,
) {
    for (entity, shield, confirmed, shown) in &mut shielded {
        let shield = match confirmed {
            Some(confirmed) => match confirmed.newest_present() {
                Some((_, confirmed)) => confirmed,
                None => continue,
            },
            None => shield,
        };
        let Some(mut shown) = shown else {
            commands.entity(entity).insert(ShownCharge(shield.charge));
            continue;
        };
        // A mining laser's steady wear isn't a hit (`crate::laser` shows it), unless it
        // breaks the shield.
        let worn_by_laser =
            lasers.contains(entity) && shown.0 - shield.charge < LASER_WEAR_PER_UPDATE;
        if shield.charge < shown.0 {
            if shield.is_broken() {
                impacts.write(ShieldImpact::Break { entity });
            } else if !worn_by_laser {
                impacts.write(ShieldImpact::Hit { entity });
            }
        }
        shown.0 = shield.charge;
    }
}

/// A child of the shielded entity, so it is drawn only in the views whose player sees it
/// (`render::apply_sight`): a shimmer never reveals a ship (PLAN §7.4).
/// A hit by a shot is shown where it struck (`show_shield_strikes`), so only other hits
/// shimmer all around.
#[allow(clippy::too_many_arguments)]
fn show_shield_impacts(
    mut impacts: MessageReader<ShieldImpact>,
    strikes: Query<&ProjectileHit>,
    shielded: Query<(&Transform, Option<&ShipStats>)>,
    config: Res<TransportConfig>,
    hit_assets: Res<HitAssets>,
    scene_buffers: Res<SceneBuffers>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<SceneMaterial>>,
    mut commands: Commands,
) {
    for impact in impacts.read() {
        let (ShieldImpact::Hit { entity } | ShieldImpact::Break { entity }) = *impact;
        let Ok((transform, ship)) = shielded.get(entity) else {
            continue;
        };
        let outline = ShieldOutline::of(ship, &config);
        let ring = meshes.add(outline.ring_mesh());
        let seed = entity.to_bits() as u32;
        match *impact {
            ShieldImpact::Hit { .. } => {
                let struck = strikes
                    .iter()
                    .any(|hit| hit.target == entity && hit.surface == HitSurface::Shield);
                if struck {
                    continue;
                }
                let effect = ShieldEffect::new(
                    &mut materials,
                    &scene_buffers,
                    SHIMMER_COLOR,
                    SHIMMER_SECS,
                    1.0,
                    0.0,
                    seed,
                );
                effect.spawn(&mut commands, entity, ring, outline);
            }
            ShieldImpact::Break { .. } => {
                let burst = match ship {
                    Some(_) => SHIP_BURST,
                    None => TRANSPORT_BURST,
                };
                let color = BURST_COLOR * burst.brightness;
                let effect = ShieldEffect::new(
                    &mut materials,
                    &scene_buffers,
                    color,
                    burst.secs,
                    burst.growth,
                    0.0,
                    seed,
                );
                effect.spawn(&mut commands, entity, ring, outline);
                let perimeter = outline.perimeter();
                for spark in 0..burst.sparks {
                    let (point, normal) =
                        outline.at(perimeter * spark as f32 / burst.sparks as f32);
                    let outward = (transform.rotation * normal.extend(0.0)).truncate();
                    let sparks = spawn_shield_sparks(
                        &mut commands,
                        &hit_assets,
                        point.extend(outline.z),
                        outward,
                        2.0,
                        seed ^ spark,
                    );
                    commands.entity(entity).add_child(sparks);
                }
                if burst.flash > 0.0 {
                    let flash = commands
                        .spawn((
                            Name::new("Shield break flash"),
                            LightPool {
                                radius: BURST_FLASH_REACH,
                                brightness: burst.flash,
                                color: BURST_COLOR * 0.4,
                            },
                            FadingFlash {
                                peak: burst.flash,
                                age: 0.0,
                                duration: burst.secs,
                            },
                            Transform::from_xyz(0.0, 0.0, outline.z),
                            ExpiresAfter(Timer::from_seconds(burst.secs, TimerMode::Once)),
                        ))
                        .id();
                    commands.entity(entity).add_child(flash);
                }
            }
        }
    }
}

/// The part of the outline a shot struck lights up, turned with the ship or transport,
/// looking as strong as the charge left (`StrikeLook`).
#[allow(clippy::too_many_arguments)]
fn show_shield_strikes(
    strikes: Query<(Entity, &ProjectileHit, &Position), Added<ProjectileHit>>,
    shielded: Query<(&Position, &Transform, &Shield, Option<&ShipStats>)>,
    config: Res<TransportConfig>,
    scene_buffers: Res<SceneBuffers>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<SceneMaterial>>,
    mut commands: Commands,
) {
    for (hit_entity, hit, position) in &strikes {
        if hit.surface != HitSurface::Shield {
            continue;
        }
        let Ok((center, transform, shield, ship)) = shielded.get(hit.target) else {
            continue;
        };
        let outline = ShieldOutline::of(ship, &config);
        let struck = onto_shield(
            position.0,
            hit.direction,
            center.0,
            transform.rotation,
            &outline,
        ) - center.0;
        let local = (transform.rotation.inverse() * struck.extend(0.0)).truncate();
        let look = StrikeLook::for_charge(shield.fraction());
        let mesh =
            meshes.add(outline.band_mesh(outline.along(local), look.half_length, look.width, true));
        let seed = hit_entity.to_bits() as u32;
        let effect = ShieldEffect::new(
            &mut materials,
            &scene_buffers,
            STRIKE_COLOR * look.brightness,
            look.secs,
            1.0,
            look.flicker,
            seed,
        );
        effect.spawn(&mut commands, hit.target, mesh, outline);
    }
}

/// A nearly empty shield crackles between hits: short flickering arcs at random places on
/// its outline, more often the emptier it is.
#[allow(clippy::too_many_arguments)]
fn crackle_weak_shields(
    time: Res<Time>,
    frame: Res<FrameCount>,
    shielded: Query<(Entity, &Shield, Option<&ShipStats>)>,
    config: Res<TransportConfig>,
    scene_buffers: Res<SceneBuffers>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<SceneMaterial>>,
    mut commands: Commands,
) {
    for (entity, shield, ship) in &shielded {
        if shield.is_broken() || shield.fraction() >= CRACKLE_BELOW {
            continue;
        }
        let seed =
            (entity.to_bits() as u32).wrapping_mul(0x9E37_79B9) ^ frame.0.wrapping_mul(0x85EB_CA6B);
        let mut random = xorshift(seed);
        let rate = CRACKLE_RATE * (1.0 - shield.fraction() / CRACKLE_BELOW);
        if random() >= rate * time.delta_secs() {
            continue;
        }
        let outline = ShieldOutline::of(ship, &config);
        let look = CRACKLE_LOOK;
        let mesh = meshes.add(outline.band_mesh(
            random() * outline.perimeter(),
            look.half_length,
            look.width,
            true,
        ));
        let effect = ShieldEffect::new(
            &mut materials,
            &scene_buffers,
            STRIKE_COLOR * look.brightness,
            look.secs,
            1.0,
            look.flicker,
            seed,
        );
        effect.spawn(&mut commands, entity, mesh, outline);
    }
}

impl ShieldEffect {
    fn new(
        materials: &mut Assets<SceneMaterial>,
        scene_buffers: &SceneBuffers,
        color: LinearRgba,
        duration: f32,
        growth: f32,
        flicker: f32,
        seed: u32,
    ) -> Self {
        let material = materials.add(scene_material(
            scene_buffers,
            additive_glow(color),
            SightFog::Fogged,
        ));
        Self {
            material,
            color,
            age: 0.0,
            duration,
            growth,
            flicker,
            seed,
        }
    }

    /// As a child of `shielded`, showing `mesh` (in its local space) at the outline's height.
    fn spawn(
        self,
        commands: &mut Commands,
        shielded: Entity,
        mesh: Handle<Mesh>,
        outline: ShieldOutline,
    ) {
        let material = self.material.clone();
        let effect = commands
            .spawn((
                Name::new("Shield effect"),
                self,
                Mesh3d(mesh),
                MeshMaterial3d(material),
                Transform::from_xyz(0.0, 0.0, outline.z),
            ))
            .id();
        commands.entity(shielded).add_child(effect);
    }
}

fn fade_shield_effects(
    time: Res<Time>,
    mut effects: Query<(Entity, &mut ShieldEffect, &mut Transform)>,
    mut materials: ResMut<Assets<SceneMaterial>>,
    mut commands: Commands,
) {
    for (entity, mut effect, mut transform) in &mut effects {
        effect.age += time.delta_secs();
        let progress = effect.age / effect.duration;
        if progress >= 1.0 {
            commands.entity(entity).despawn();
            continue;
        }
        let expansion = 1.0 - (1.0 - progress).powi(3);
        let scale = 1.0 + (effect.growth - 1.0) * expansion;
        transform.scale = Vec3::new(scale, scale, 1.0);
        let flicker_step = (effect.age * FLICKER_HZ) as u32;
        let flicker =
            1.0 - effect.flicker * xorshift(effect.seed ^ flicker_step.wrapping_mul(0x2545_F491))();
        if let Some(mut material) = materials.get_mut(&effect.material) {
            material.base.base_color = (effect.color * (1.0 - progress).powi(2) * flicker).into();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHIP_RADIUS: f32 = ShieldOutline::SHIP.radius;

    #[test]
    fn a_shield_hit_shows_where_the_shot_crossed_the_ring() {
        let outline = ShieldOutline::SHIP;
        // Shot flying +Y, hitting the hull 1 m below the centre.
        let at = onto_shield(
            Vec2::new(0.0, -1.0),
            Dir2::Y,
            Vec2::ZERO,
            Quat::IDENTITY,
            &outline,
        );
        assert!((at - Vec2::new(0.0, -SHIP_RADIUS)).length() < 1e-4, "{at}");
        // Off-centre: still on the ring, on the near side.
        let at = onto_shield(
            Vec2::new(1.0, -1.0),
            Dir2::Y,
            Vec2::ZERO,
            Quat::IDENTITY,
            &outline,
        );
        assert!(
            (at.length() - SHIP_RADIUS).abs() < 1e-4 && at.y < -1.0,
            "{at}"
        );
    }

    #[test]
    fn a_transport_shield_hugs_its_hull_and_takes_shots_on_it() {
        let config = TransportConfig::default();
        let outline = ShieldOutline::transport(&config);
        // Every hull corner is inside, and the outline stays close to the hull.
        for corner in [
            Vec2::ONE,
            Vec2::NEG_ONE,
            Vec2::X - Vec2::Y,
            Vec2::Y - Vec2::X,
        ] {
            let distance = outline.signed_distance(corner * config.half_size);
            assert!(
                distance < 0.0 && distance > -1.0,
                "corner {corner}: {distance}"
            );
        }
        // A shot from the side, on a transport turned a quarter: it lands off the hull's
        // flank, which now faces -Y.
        let rotation = Quat::from_rotation_z(FRAC_PI_2);
        let position = Vec2::new(10.0, 5.0);
        let at = onto_shield(
            position + Vec2::new(0.0, -config.half_size.x),
            Dir2::Y,
            position,
            rotation,
            &outline,
        );
        let expected = position - Vec2::Y * (config.half_size.x + ShieldOutline::TRANSPORT_MARGIN);
        assert!(at.distance(expected) < 1e-3, "{at} vs {expected}");
    }

    #[test]
    fn walking_the_outline_and_finding_a_point_on_it_agree() {
        let outline = ShieldOutline::transport(&TransportConfig::default());
        let perimeter = outline.perimeter();
        for step in 0..40 {
            let along = perimeter * step as f32 / 40.0;
            let (point, normal) = outline.at(along);
            assert!(
                outline.signed_distance(point).abs() < 1e-3,
                "on the outline at {along}"
            );
            assert!(
                outline.signed_distance(point + normal * 0.1) > 0.0,
                "the normal points out at {along}"
            );
            let found = outline.along(point);
            let gap = (found - along).abs().min(perimeter - (found - along).abs());
            assert!(gap < 1e-3, "{along} found at {found}");
        }
    }

    #[test]
    fn a_weak_shield_strikes_bigger_dimmer_and_flickering() {
        let (strong, weak) = (StrikeLook::for_charge(1.0), StrikeLook::for_charge(0.1));
        assert!(weak.half_length > strong.half_length && weak.brightness < strong.brightness);
        assert!(strong.flicker == 0.0 && weak.flicker > 0.5);
    }
}
