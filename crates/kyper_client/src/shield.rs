//! Shields, on ships and transports alike: a glossy blue bubble that follows the hull and
//! shows only while something happens to it. Presentation only.
//!
//! A shot lights the bubble up where it strikes; other hits (rock bumps, blasts) make all of
//! it shimmer; a break tears it apart. A shield charge in use fills it from stern to bow, and
//! it flashes when the charge arrives.
//!
//! The remaining charge shows in how the shield takes a hit, not in a bar: a strong shield
//! answers with a small, bright, crisp flare, a weak one with a wider, dimmer, flickering and
//! patchy one and more sparks (`crate::hit`), and a nearly empty one crackles now and then
//! between hits.
//!
//! The strikes come from [`ShotLanded`]; [`ShieldImpact`] tells of everything else that
//! takes charge, once, from the replicated `Shield`, not from the sim's `ShieldBroken`
//! message, which can be emitted again during a rollback. A network client follows the
//! server's confirmed charge, not its predicted one: a rollback correction can lower the
//! predicted charge again for a hit already shown.

use avian2d::prelude::Position;
use bevy::{diagnostic::FrameCount, prelude::*};
use kyper_sim::{geometry::convex_hull, prelude::*};
use lightyear::prelude::ConfirmedHistory;

use crate::confirmed::confirmed_state;
use crate::docking::DockingStep;
use crate::hit::{
    DamageLayer, HitAssets, ShotLanded, UnseenBoltDamage, detect_landed_shots, spawn_shield_sparks,
};
use crate::item_effects::{ItemTookEffect, UseGlow, detect_item_effects};
use crate::laser::LaserTargets;
use crate::lighting::{
    LightPool, MAX_EDGES, MAX_STRIKES, SceneBuffers, ShieldMaterial, ShieldParams,
};
use crate::random::decoration_random;

/// A drop in charge smaller than this, on a shield a mining laser burns, is the laser's
/// wear: a few ticks' worth, as an update from the server can bring several at once. A hit
/// by anything else is bigger.
const LASER_WEAR_PER_UPDATE: f32 = 2.0;
/// The whole bubble shimmering after a bump or blast, and flashing as a charge arrives.
const SHIMMER: Film = Film {
    brightness: 0.8,
    secs: 0.35,
};
const RECHARGED: Film = Film {
    brightness: 2.6,
    secs: 0.7,
};
/// A strike on a full shield and on a nearly empty one. In between, it blends.
const STRIKE_FULL: StrikeLook = StrikeLook {
    reach: 0.75,
    brightness: 4.0,
    film: 0.45,
    secs: 0.35,
    flicker: 0.0,
};
const STRIKE_EMPTY: StrikeLook = StrikeLook {
    reach: 1.6,
    brightness: 2.2,
    film: 0.4,
    secs: 0.55,
    flicker: 0.8,
};
/// How far a strike has spread by its end, of its reach: it starts at half.
const STRIKE_SPREAD: f32 = 1.5;
/// How often (Hz) a flickering strike or crackle changes brightness.
const FLICKER_HZ: f32 = 28.0;
/// Below this share of its charge a shield crackles between hits, more often the emptier
/// it is, up to `CRACKLE_RATE` crackles a second.
const CRACKLE_BELOW: f32 = 0.35;
const CRACKLE_RATE: f32 = 4.0;
const CRACKLE_LOOK: StrikeLook = StrikeLook {
    reach: 0.6,
    brightness: 2.0,
    film: 0.12,
    secs: 0.14,
    flicker: 1.0,
};
const SHIP_BURST: BurstLook = BurstLook {
    growth: 2.2,
    secs: 0.5,
    sparks: 0,
};
/// A transport's break is bigger, lasts longer and throws sparks all round.
const TRANSPORT_BURST: BurstLook = BurstLook {
    growth: 3.5,
    secs: 0.9,
    sparks: 14,
};
/// The light the bubble casts at a film brightness of 1; a break's is that of
/// `BURST_LIGHT`. It reaches this far (m) past the outline.
const GLOW_COLOR: LinearRgba = LinearRgba::rgb(0.4, 1.1, 2.2);
const FILM_LIGHT: f32 = 0.5;
const BURST_LIGHT: f32 = 2.5;
const LIGHT_REACH: f32 = 5.0;

pub fn plugin(app: &mut App) {
    app.add_message::<ShieldImpact>().add_systems(
        Update,
        (
            outline_shields,
            detect_shield_impacts,
            show_shield_strikes,
            show_shield_impacts,
            show_recharged_shields,
            crackle_weak_shields,
            draw_shields,
        )
            .chain()
            .after(detect_landed_shots)
            .after(detect_item_effects),
    );
}

/// Something other than a shot ([`ShotLanded`]) taking charge from a shield, or anything
/// breaking it.
#[derive(Message, Clone, Copy, Debug, PartialEq)]
pub enum ShieldImpact {
    /// A bump or a blast.
    Knock {
        entity: Entity,
    },
    Break {
        entity: Entity,
    },
}

/// The shield charge the client last showed for a ship or transport.
#[derive(Component)]
struct ShownCharge(f32);

/// The shape of a shield, on the shielded entity and in its local space: the convex hull of
/// its body, some way out and with its corners smoothed.
#[derive(Component, Clone, Debug, PartialEq)]
pub(crate) struct ShieldOutline {
    /// The hull's edges: the outward normal, and the edge's distance (m) from the origin
    /// along it. At most [`MAX_EDGES`].
    edges: Vec<(Vec2, f32)>,
    /// The hull's extent.
    bounds: Rect,
    /// How far (m) out it stands.
    margin: f32,
    /// How softly (m) its corners bend.
    smoothing: f32,
    /// Height (m) it is drawn at. It covers the body even where that is higher.
    z: f32,
}

impl ShieldOutline {
    const SHIP_MARGIN: f32 = 0.5;
    const TRANSPORT_MARGIN: f32 = 0.9;

    fn ship(stats: &ShipStats, modules: &ModuleConfig) -> Self {
        Self::around(&stats.outline(modules), Self::SHIP_MARGIN, 0.14, 0.5)
    }

    /// Round the hull, and the ship in its berth.
    fn transport(config: &TransportConfig, berthed: Option<&ShipStats>) -> Self {
        let hull = Rect::from_center_half_size(Vec2::ZERO, config.half_size);
        let berthed = berthed.map(|ship| {
            let (place, bounds) = (config.berth_place(ship), ship.bounds());
            Rect::from_corners(place + bounds.min, place + bounds.max)
        });
        let corners: Vec<Vec2> = [Some(hull), berthed]
            .into_iter()
            .flatten()
            .flat_map(|area| {
                [
                    area.min,
                    area.max,
                    Vec2::new(area.min.x, area.max.y),
                    Vec2::new(area.max.x, area.min.y),
                ]
            })
            .collect();
        Self::around(&corners, Self::TRANSPORT_MARGIN, 0.55, 0.5)
    }

    fn around(body: &[Vec2], margin: f32, smoothing: f32, z: f32) -> Self {
        let corners = convex_hull(body);
        let next = corners.iter().cycle().skip(1);
        let mut sides: Vec<(Vec2, Vec2)> = corners.iter().copied().zip(next.copied()).collect();
        // Without its shortest edges the shape only gets a little bigger.
        sides.sort_by(|a, b| b.0.distance(b.1).total_cmp(&a.0.distance(a.1)));
        sides.truncate(MAX_EDGES);
        Self {
            edges: sides
                .into_iter()
                .map(|(start, end)| {
                    let normal = -(end - start).normalize_or_zero().perp();
                    (normal, normal.dot(start))
                })
                .collect(),
            bounds: Rect::from_corners(
                corners
                    .iter()
                    .copied()
                    .reduce(Vec2::min)
                    .unwrap_or_default(),
                corners
                    .iter()
                    .copied()
                    .reduce(Vec2::max)
                    .unwrap_or_default(),
            ),
            margin,
            smoothing,
            z,
        }
    }

    /// Negative inside, positive outside: about the distance (m) from the outline. The
    /// distances from the edges run into one another by a smooth maximum, which rounds the
    /// corners. `outline` in `shield_material.wesl` is the same.
    fn signed_distance(&self, point: Vec2) -> f32 {
        let distances = || {
            let beyond = |&(normal, offset): &(Vec2, f32)| normal.dot(point) - offset;
            self.edges.iter().map(beyond)
        };
        let nearest = distances().fold(f32::NEG_INFINITY, f32::max);
        let sum: f32 = distances()
            .map(|distance| ((distance - nearest) / self.smoothing).exp())
            .sum();
        nearest + self.smoothing * sum.ln() - self.margin
    }

    /// Where a shot that reached `point` (local) flying along `direction` (local, unit)
    /// crossed the outline on its way in. `point` itself if it is not inside.
    fn entry(&self, point: Vec2, direction: Vec2) -> Vec2 {
        if self.signed_distance(point) >= 0.0 {
            return point;
        }
        // The outline is convex: going back along the shot, it is crossed exactly once.
        let (mut inside, mut outside) = (0.0, self.bounds.size().length() + 2.0 * self.margin);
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

    /// The point of the outline at `angle` (rad), seen from its middle.
    fn at_angle(&self, angle: f32) -> Vec2 {
        self.entry(self.bounds.center(), -Vec2::from_angle(angle))
    }

    /// A panel over the outline and `growth` (m) around it, its UVs the local position.
    fn panel(&self, growth: f32) -> Mesh {
        let area = self.bounds.inflate(self.margin + growth);
        let mut mesh = Rectangle::from_size(area.size())
            .mesh()
            .build()
            .translated_by(area.center().extend(0.0));
        let positions = mesh
            .attribute(Mesh::ATTRIBUTE_POSITION)
            .and_then(|positions| positions.as_float3())
            .expect("a rectangle has positions");
        let uvs: Vec<[f32; 2]> = positions.iter().map(|&[x, y, _]| [x, y]).collect();
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
        mesh
    }

    /// How far (m) its middle lies in from the rim.
    fn depth(&self) -> f32 {
        -self.signed_distance(self.bounds.center())
    }

    fn write_to(&self, params: &mut ShieldParams) {
        params.edges = [Vec4::ZERO; MAX_EDGES];
        for (packed, &(normal, offset)) in params.edges.iter_mut().zip(&self.edges) {
            *packed = normal.extend(offset).extend(0.0);
        }
        params.edge_count = self.edges.len() as u32;
        params.margin = self.margin;
        params.smoothing = self.smoothing;
        params.depth = self.depth();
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
    /// How far (m) it lights the film.
    reach: f32,
    brightness: f32,
    /// How bright the rest of the bubble gets.
    film: f32,
    secs: f32,
    /// 0: steady, 1: flickers out entirely.
    flicker: f32,
}

impl StrikeLook {
    /// For a shield left with `charge` (share of its maximum).
    fn for_charge(charge: f32) -> Self {
        let weakness = 1.0 - charge.clamp(0.0, 1.0);
        let blend = |full: f32, empty: f32| full.lerp(empty, weakness);
        Self {
            reach: blend(STRIKE_FULL.reach, STRIKE_EMPTY.reach),
            brightness: blend(STRIKE_FULL.brightness, STRIKE_EMPTY.brightness),
            film: blend(STRIKE_FULL.film, STRIKE_EMPTY.film),
            secs: blend(STRIKE_FULL.secs, STRIKE_EMPTY.secs),
            flicker: blend(STRIKE_FULL.flicker, STRIKE_EMPTY.flicker),
        }
    }
}

/// How the whole bubble lights up.
#[derive(Clone, Copy)]
struct Film {
    brightness: f32,
    secs: f32,
}

/// How a shield's break shows.
struct BurstLook {
    /// How far (m) the shreds fly.
    growth: f32,
    secs: f32,
    /// Spark bursts thrown out all round the outline.
    sparks: u32,
}

impl BurstLook {
    fn of(is_ship: bool) -> Self {
        if is_ship { SHIP_BURST } else { TRANSPORT_BURST }
    }
}

/// Something that lights a bubble up and fades.
struct Fading<T> {
    look: T,
    age: f32,
    secs: f32,
}

impl<T> Fading<T> {
    fn new(look: T, secs: f32) -> Self {
        Self {
            look,
            age: 0.0,
            secs,
        }
    }

    /// Ages it by `delta` (s); whether it still shows.
    fn advance(&mut self, delta: f32) -> bool {
        self.age += delta;
        self.age < self.secs
    }

    fn progress(&self) -> f32 {
        (self.age / self.secs).min(1.0)
    }

    /// Falls from 1 to 0, quickly at first.
    fn left(&self) -> f32 {
        (1.0 - self.progress()).powi(2)
    }
}

struct Strike {
    /// Where, in the body's frame.
    at: Vec2,
    look: StrikeLook,
    seed: u32,
}

impl Fading<Strike> {
    /// Its brightness now, of what it started with.
    fn level(&self) -> f32 {
        let step = (self.age * FLICKER_HZ) as u32;
        let random = decoration_random(self.look.seed ^ step.wrapping_mul(0x2545_F491) | 1)();
        self.left() * (1.0 - self.look.look.flicker * random)
    }
}

/// What a shield's bubble shows right now, on the shielded entity.
#[derive(Component)]
struct ShieldBubble {
    /// The panel it is drawn on: a child, so it follows the body and is drawn only in the
    /// views whose player sees it (`render::apply_sight`): a bubble never reveals a ship
    /// (PLAN §7.4).
    panel: Entity,
    strikes: Vec<Fading<Strike>>,
    films: Vec<Fading<Film>>,
    burst: Option<Fading<BurstLook>>,
    recharge: UseGlow,
}

impl ShieldBubble {
    fn strike(&mut self, at: Vec2, look: StrikeLook, seed: u32) {
        if self.strikes.len() == MAX_STRIKES {
            self.strikes.remove(0);
        }
        self.strikes
            .push(Fading::new(Strike { at, look, seed }, look.secs));
    }

    fn light_up(&mut self, film: Film) {
        self.films.push(Fading::new(film, film.secs));
    }
}

/// Gives every shield its outline and bubble, and a ship that is refitted a new outline, as
/// well as a transport that takes its caller in or lets it go.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn outline_shields(
    shielded: Query<
        (
            Entity,
            Option<&ShipStats>,
            Option<(&Transport, &DockingStep)>,
            Option<&ShieldBubble>,
        ),
        (
            With<Shield>,
            Or<(Added<Shield>, Changed<ShipStats>, Changed<DockingStep>)>,
        ),
    >,
    ships: Query<&ShipStats>,
    modules: Res<ModuleConfig>,
    transports: Res<TransportConfig>,
    scene_buffers: Res<SceneBuffers>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<ShieldMaterial>>,
    mut commands: Commands,
) {
    for (entity, ship, docking, bubble) in &shielded {
        let outline = match ship {
            Some(stats) => ShieldOutline::ship(stats, &modules),
            // The only other shielded body.
            None => {
                let berthed = docking
                    .filter(|(_, step)| step.holds_ship())
                    .and_then(|(transport, _)| ships.get(transport.caller).ok());
                ShieldOutline::transport(&transports, berthed)
            }
        };
        let growth = BurstLook::of(ship.is_some()).growth;
        let mut material = ShieldMaterial::new(&scene_buffers);
        outline.write_to(&mut material.params);
        let drawn = (
            Mesh3d(meshes.add(outline.panel(growth))),
            MeshMaterial3d(materials.add(material)),
            Transform::from_xyz(0.0, 0.0, outline.z),
            LightPool {
                radius: outline.bounds.half_size().max_element() + LIGHT_REACH,
                brightness: 0.0,
                color: GLOW_COLOR,
            },
        );
        match bubble {
            Some(bubble) => {
                commands.entity(bubble.panel).insert(drawn);
                commands.entity(entity).insert(outline);
            }
            None => {
                let panel = commands
                    .spawn((
                        Name::new("Shield bubble"),
                        drawn,
                        Visibility::Hidden,
                        ChildOf(entity),
                    ))
                    .id();
                commands.entity(entity).insert((
                    outline,
                    ShieldBubble {
                        panel,
                        strikes: Vec::new(),
                        films: Vec::new(),
                        burst: None,
                        recharge: UseGlow::default(),
                    },
                ));
            }
        }
    }
}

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
    time: Res<Time>,
    mut bolts: ResMut<UnseenBoltDamage>,
    mut impacts: MessageWriter<ShieldImpact>,
    mut commands: Commands,
) {
    for (entity, shield, confirmed, shown) in &mut shielded {
        let Some(shield) = confirmed_state(shield, confirmed) else {
            continue;
        };
        let Some(mut shown) = shown else {
            commands.entity(entity).insert(ShownCharge(shield.charge));
            continue;
        };
        let lost = shown.0 - shield.charge;
        shown.0 = shield.charge;
        if lost <= 0.0 {
            continue;
        }
        // A mining laser's steady wear isn't a hit (`crate::laser` shows it), unless it
        // breaks the shield.
        let worn_by_laser = lasers.contains(entity) && lost < LASER_WEAR_PER_UPDATE;
        if shield.is_broken() {
            bolts.explains_loss(entity, DamageLayer::Shield, time.elapsed_secs());
            impacts.write(ShieldImpact::Break { entity });
        } else if !worn_by_laser
            && !bolts.explains_loss(entity, DamageLayer::Shield, time.elapsed_secs())
        {
            impacts.write(ShieldImpact::Knock { entity });
        }
    }
}

fn show_shield_strikes(
    mut landed: MessageReader<ShotLanded>,
    mut shielded: Query<(
        &Position,
        &Transform,
        &Shield,
        &ShieldOutline,
        &mut ShieldBubble,
    )>,
) {
    for shot in landed.read() {
        if shot.surface != HitSurface::Shield {
            continue;
        }
        let Ok((center, transform, shield, outline, mut bubble)) = shielded.get_mut(shot.target)
        else {
            continue;
        };
        let local = transform.rotation.inverse() * (shot.at - center.0).extend(0.0);
        let mut look = StrikeLook::for_charge(shield.fraction());
        // Wider on a big shield, or it would be lost on it.
        look.reach *= outline.depth().max(1.0).sqrt();
        bubble.strike(local.truncate(), look, shot.seed);
        bubble.light_up(Film {
            brightness: look.film,
            secs: look.secs,
        });
    }
}

fn show_shield_impacts(
    mut impacts: MessageReader<ShieldImpact>,
    mut shielded: Query<(
        &Transform,
        &ShieldOutline,
        &mut ShieldBubble,
        Has<ShipStats>,
    )>,
    hit_assets: Res<HitAssets>,
    mut commands: Commands,
) {
    for impact in impacts.read() {
        let (ShieldImpact::Knock { entity } | ShieldImpact::Break { entity }) = *impact;
        let Ok((transform, outline, mut bubble, is_ship)) = shielded.get_mut(entity) else {
            continue;
        };
        match impact {
            ShieldImpact::Knock { .. } => bubble.light_up(SHIMMER),
            ShieldImpact::Break { .. } => {
                let look = BurstLook::of(is_ship);
                for spark in 0..look.sparks {
                    let angle = std::f32::consts::TAU * spark as f32 / look.sparks as f32;
                    let outward = transform.rotation * Vec2::from_angle(angle).extend(0.0);
                    let sparks = spawn_shield_sparks(
                        &mut commands,
                        &hit_assets,
                        outline.at_angle(angle).extend(outline.z),
                        outward.truncate(),
                        2.0,
                        entity.to_bits() as u32 ^ spark,
                    );
                    commands.entity(entity).add_child(sparks);
                }
                let secs = look.secs;
                bubble.burst = Some(Fading::new(look, secs));
            }
        }
    }
}

fn show_recharged_shields(
    mut effects: MessageReader<ItemTookEffect>,
    mut bubbles: Query<&mut ShieldBubble>,
) {
    for effect in effects.read() {
        if effect.kind == ItemKind::ShieldCharge
            && let Ok(mut bubble) = bubbles.get_mut(effect.ship)
        {
            bubble.light_up(RECHARGED);
        }
    }
}

/// A nearly empty shield crackles between hits: short flickering flares at random places on
/// its outline, more often the emptier it is.
fn crackle_weak_shields(
    time: Res<Time>,
    frame: Res<FrameCount>,
    mut shielded: Query<(Entity, &Shield, &ShieldOutline, &mut ShieldBubble)>,
) {
    for (entity, shield, outline, mut bubble) in &mut shielded {
        if shield.is_broken() || shield.fraction() >= CRACKLE_BELOW {
            continue;
        }
        let seed =
            (entity.to_bits() as u32).wrapping_mul(0x9E37_79B9) ^ frame.0.wrapping_mul(0x85EB_CA6B);
        let mut random = decoration_random(seed | 1);
        let rate = CRACKLE_RATE * (1.0 - shield.fraction() / CRACKLE_BELOW);
        if random() >= rate * time.delta_secs() {
            continue;
        }
        let at = outline.at_angle(random() * std::f32::consts::TAU);
        bubble.strike(at, CRACKLE_LOOK, seed);
        bubble.light_up(Film {
            brightness: CRACKLE_LOOK.film,
            secs: CRACKLE_LOOK.secs,
        });
    }
}

/// Ages what each bubble shows and draws it; a bubble with nothing to show is hidden.
fn draw_shields(
    time: Res<Time>,
    tick: Res<SimTick>,
    config: Res<ItemConfig>,
    mut shielded: Query<(&mut ShieldBubble, &ShieldOutline, &Shield, Option<&ItemUse>)>,
    mut panels: Query<(
        &MeshMaterial3d<ShieldMaterial>,
        &mut Visibility,
        &mut LightPool,
    )>,
    mut materials: ResMut<Assets<ShieldMaterial>>,
) {
    let delta = time.delta_secs();
    for (mut bubble, outline, shield, item_use) in &mut shielded {
        let bubble = &mut *bubble;
        bubble.strikes.retain_mut(|strike| strike.advance(delta));
        bubble.films.retain_mut(|film| film.advance(delta));
        bubble.burst.take_if(|burst| !burst.advance(delta));
        bubble
            .recharge
            .follow(item_use, ItemKind::ShieldCharge, &tick, &config, delta);

        let Ok((material, mut visibility, mut light)) = panels.get_mut(bubble.panel) else {
            continue;
        };
        let idle = bubble.strikes.is_empty()
            && bubble.films.is_empty()
            && bubble.burst.is_none()
            && !bubble.recharge.shows();
        if idle {
            visibility.set_if_neq(Visibility::Hidden);
            if light.brightness != 0.0 {
                light.brightness = 0.0;
            }
            continue;
        }
        visibility.set_if_neq(Visibility::Inherited);
        let Some(mut material) = materials.get_mut(&material.0) else {
            continue;
        };
        let params = &mut material.params;
        params.strikes = [Vec4::ZERO; MAX_STRIKES];
        for (packed, strike) in params.strikes.iter_mut().zip(&bubble.strikes) {
            let Strike { at, look, .. } = strike.look;
            let reach = look.reach * 0.5.lerp(STRIKE_SPREAD, strike.progress().sqrt());
            *packed = Vec4::new(at.x, at.y, look.brightness * strike.level(), reach);
        }
        params.strike_count = bubble.strikes.len() as u32;
        // The brightest counts, so rapid fire doesn't pile up to a glare.
        let film = |film: &Fading<Film>| film.look.brightness * film.left();
        params.film = bubble.films.iter().map(film).fold(0.0, f32::max);
        params.weakness = 1.0 - shield.fraction();
        (params.burst_growth, params.burst) = match &bubble.burst {
            Some(burst) => {
                let flown = 1.0 - (1.0 - burst.progress()).powi(3);
                (burst.look.growth * flown, burst.left())
            }
            None => (0.0, 0.0),
        };
        params.recharge = bubble.recharge.level;
        let length = outline.bounds.inflate(outline.margin);
        params.recharge_front = length.min.y.lerp(length.max.y, bubble.recharge.progress);
        params.seconds = time.elapsed_secs_wrapped();
        light.brightness =
            FILM_LIGHT * params.film.max(params.recharge) + BURST_LIGHT * params.burst;
    }
}

#[cfg(test)]
mod tests {
    use lightyear::prelude::Tick;

    use super::*;

    fn ship_outline() -> (ShieldOutline, Vec<Vec2>) {
        let modules = ModuleConfig::default();
        let stats = ShipStats::new(&StockFitting::Heavy.fitting(), &modules);
        (
            ShieldOutline::ship(&stats, &modules),
            stats.outline(&modules),
        )
    }

    #[test]
    fn a_shield_follows_the_hull_closely_with_all_of_it_inside() {
        let (ship, hull) = ship_outline();
        let config = TransportConfig::default();
        let half = config.half_size;
        let corners = vec![half, -half, half * Vec2::new(-1.0, 1.0)];
        for (outline, corners) in [
            (ship, hull),
            (ShieldOutline::transport(&config, None), corners),
        ] {
            for corner in corners {
                let distance = outline.signed_distance(corner);
                assert!(
                    distance < -0.1 && distance > -1.3,
                    "corner {corner}: {distance}"
                );
            }
        }
    }

    #[test]
    fn a_shield_hit_shows_where_the_shot_crossed_the_outline() {
        let (outline, _) = ship_outline();
        // From the side, on a ship turned a quarter: its flank faces -Y.
        let rotation = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
        let position = Vec2::new(10.0, 5.0);
        let at = onto_shield(position, Dir2::Y, position, rotation, &outline);
        let local = (rotation.inverse() * (at - position).extend(0.0)).truncate();
        assert!(outline.signed_distance(local).abs() < 1e-3, "{local}");
        assert!((at.x - position.x).abs() < 1e-3 && at.y < position.y - 0.5);
    }

    #[test]
    fn a_weak_shield_strikes_bigger_dimmer_and_flickering() {
        let (strong, weak) = (StrikeLook::for_charge(1.0), StrikeLook::for_charge(0.1));
        assert!(weak.reach > strong.reach && weak.brightness < strong.brightness);
        assert!(strong.flicker == 0.0 && weak.flicker > 0.5);
    }

    fn detector() -> App {
        let mut app = App::new();
        app.init_resource::<Time>()
            .init_resource::<LaserTargets>()
            .init_resource::<UnseenBoltDamage>()
            .add_message::<ShotLanded>()
            .add_message::<ShieldImpact>()
            .add_systems(Update, (detect_landed_shots, detect_shield_impacts).chain());
        app
    }

    fn impacts(app: &mut App) -> Vec<ShieldImpact> {
        app.update();
        app.world_mut()
            .resource_mut::<Messages<ShieldImpact>>()
            .drain()
            .collect()
    }

    #[test]
    fn a_bolts_loss_is_left_to_the_shot_and_a_bumps_is_a_knock() {
        let mut app = detector();
        let ship = app.world_mut().spawn(Shield::new(100.0)).id();
        impacts(&mut app);
        let lose = |app: &mut App, amount: f32| {
            app.world_mut().get_mut::<Shield>(ship).unwrap().charge -= amount;
        };

        app.world_mut().spawn((
            ProjectileHit {
                target: ship,
                surface: HitSurface::Shield,
                direction: Dir2::Y,
                kind: ProjectileKind::Bolt,
                until_tick: 16,
            },
            Position::default(),
        ));
        lose(&mut app, 10.0);
        assert_eq!(impacts(&mut app), []);

        // Though the bolt's `ProjectileHit` is still there.
        lose(&mut app, 10.0);
        assert_eq!(impacts(&mut app), [ShieldImpact::Knock { entity: ship }]);
        lose(&mut app, 80.0);
        assert_eq!(impacts(&mut app), [ShieldImpact::Break { entity: ship }]);
    }

    #[test]
    fn only_the_confirmed_charge_counts_where_it_is_predicted() {
        let mut app = detector();
        let mut confirmed = ConfirmedHistory::<Shield>::default();
        confirmed.insert_present(Tick(1), Shield::new(100.0));
        let ship = app.world_mut().spawn((Shield::new(100.0), confirmed)).id();
        impacts(&mut app);

        // Predicted, taken back by a rollback and predicted again.
        for charge in [60.0, 100.0, 60.0] {
            app.world_mut().get_mut::<Shield>(ship).unwrap().charge = charge;
            assert_eq!(impacts(&mut app), []);
        }
        let hit = Shield {
            charge: 60.0,
            max: 100.0,
        };
        app.world_mut()
            .get_mut::<ConfirmedHistory<Shield>>(ship)
            .unwrap()
            .insert_present(Tick(2), hit);
        assert_eq!(impacts(&mut app), [ShieldImpact::Knock { entity: ship }]);
        assert_eq!(impacts(&mut app), []);
    }
}
