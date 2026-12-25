//! Hit effects where a shot lands: a small burst of sparks thrown back out against the
//! shot, blue where a shield takes it, yellow off a hull, orange off rock; a few motes of
//! dust off hulls and rocks, lit like blast dust (a shield hit is a clean energy splash);
//! and a tiny flash of light. Built like the explosions
//! (`crate::explosion`), only much smaller and shorter. Presentation only.
//!
//! Every hit shares the effect assets of its surface; only its direction and strength are set
//! per hit.
//!
//! [`ShotLanded`] tells of each landed shot once: these effects, the shield's bubble
//! (`crate::shield`) and the impact sounds (`crate::audio`) read it. It comes from the
//! replicated `ProjectileHit` the sim leaves where a shot lands, not from its `Damage`
//! message, which can be emitted again during a rollback. The health and shield charge a bolt
//! takes change too: [`UnseenBoltDamage`] tells whoever watches those which losses are a
//! bolt's, so no hit shows or sounds twice.

use avian2d::prelude::{Position, SpatialQuery, SpatialQueryFilter};
use bevy::{camera::visibility::RenderLayers, platform::collections::HashMap, prelude::*};
use bevy_hanabi::{Gradient, prelude::*};
use kyper_sim::light::blocked_by_cross_section;
use kyper_sim::prelude::*;

use crate::blast_dust::{BLAST_DUST_TEXTURE_SLOTS, BlastDustModifier, DustLook, MOTE_ALBEDO};
use crate::camera::PlayerView;
use crate::explosion::{ExpiresAfter, FadingFlash, LIGHT_VIEW_PROPERTY, ReadsMediaGrid};
use crate::lighting::{LightPool, MediaGrid};
use crate::random::decoration_random;
use crate::render::LocalSight;
use crate::shield::{ShieldOutline, onto_shield};

/// Over the ships, like the explosions.
pub(crate) const HIT_Z: f32 = 0.6;
/// On a rock: in the plane, where the sim cuts it (its cross-section) and its substances sit.
pub(crate) const ROCK_HIT_Z: f32 = 0.0;

/// Name of the effect property holding the way the sparks and dust are thrown (a unit
/// vector in the plane): straight back against the shot.
const DIRECTION_PROPERTY: &str = "direction";
/// Name of the effect property scaling how far they fly: 1 for a bolt, more for a charged
/// shot.
const STRENGTH_PROPERTY: &str = "strength";
/// Name of the sparks' property holding a motion (m/s) they carry on: that of what broke.
const MOTION_PROPERTY: &str = "motion";
/// Bursts of hull sparks that together fly off all round something breaking.
const SPARK_RING_BURSTS: u32 = 3;
/// How much more a fully charged shot throws than a bolt.
const FULL_CHARGE_STRENGTH: f32 = 2.5;
/// The same of an ion shot.
const ION_STRENGTH: f32 = 1.8;
/// A nearly empty shield throws this many more spark bursts than a full one, this much
/// further: a weak shield splashes.
const WEAK_SHIELD_EXTRA_SPARKS: f32 = 3.0;
const WEAK_SHIELD_EXTRA_STRENGTH: f32 = 0.6;

const SPARK_LIFETIME_MIN: f32 = 0.15;
const SPARK_LIFETIME_MAX: f32 = 0.35;
/// Sparks where a chip comes off a rock (`crate::explosion`): more than a shot strikes.
const CHIP_SPARK_PARTICLES: f32 = 30.0;
/// How far a grenade launcher's muzzle smoke is blown, on the scale of a bolt's dust.
const MUZZLE_SMOKE_STRENGTH: f32 = 2.5;
/// A drill's dust billows this far (m) below the plane, under the ships, so that it shows
/// all round a drilling ship without hiding it, its arms or the bit.
const DRILL_DUST_Z: f32 = -0.6;

/// How one kind of dust is thrown.
struct DustThrow {
    name: &'static str,
    look: DustLook,
    particles: f32,
    /// How far (m) round the spot the particles start.
    start_radius: f32,
    /// The slowest and the fastest (m/s), and how quickly (1/s) drag stops them.
    speed: (f32, f32),
    drag: f32,
    /// Half the angle (rad) they spread over, around straight out.
    spread: f32,
    /// The smallest and the biggest (m) as they start, mostly small, and how many times as
    /// big they are at the end.
    size: (f32, f32),
    growth: f32,
    /// The shortest and the longest they last (s), and the share of it by which they have
    /// faded in.
    lifetime: (f32, f32),
    shown_by: f32,
}

/// The few motes a shot knocks off a rock or a hull.
const HIT_DUST: DustThrow = DustThrow {
    name: "hit dust",
    look: DustLook::Mote,
    particles: 14.0,
    start_radius: 0.05,
    speed: (0.4, 2.0),
    drag: 2.5,
    spread: 1.3,
    size: (0.04, 0.1),
    growth: 1.0,
    lifetime: (0.6, 1.4),
    shown_by: 0.05,
};
/// Where a chip comes off a rock (`crate::explosion`): more than a shot knocks off.
const CHIP_DUST: DustThrow = DustThrow {
    name: "chip dust",
    particles: 60.0,
    ..HIT_DUST
};
/// What a drill grinds out of a rock: soft puffs that billow out to either side of the
/// drill and hang there, to be seen from the follow camera, and bits flying further.
const DRILL_PUFFS: DustThrow = DustThrow {
    name: "drill dust puffs",
    look: DustLook::Cloud,
    particles: 5.0,
    start_radius: 0.25,
    speed: (0.8, 3.4),
    drag: 1.1,
    spread: 1.9,
    size: (0.8, 1.5),
    growth: 2.2,
    lifetime: (1.8, 3.2),
    // Once they are off the bit, so they don't pale the arms and the bit where the
    // headlight shines on them.
    shown_by: 0.25,
};
const DRILL_MOTES: DustThrow = DustThrow {
    name: "drill dust motes",
    look: DustLook::Mote,
    particles: 36.0,
    start_radius: 0.15,
    speed: (0.8, 6.0),
    drag: 1.6,
    spread: 1.7,
    size: (0.06, 0.18),
    growth: 1.0,
    lifetime: (1.0, 2.6),
    shown_by: 0.05,
};

/// A puff of smoke off a damaged part of a ship (`crate::part_damage`), left behind as the
/// ship flies on.
const DAMAGE_SMOKE: DustThrow = DustThrow {
    name: "damage smoke",
    look: DustLook::Cloud,
    particles: 3.0,
    start_radius: 0.12,
    speed: (0.2, 0.9),
    drag: 1.2,
    spread: 1.2,
    size: (0.35, 0.7),
    growth: 2.4,
    lifetime: (0.9, 1.7),
    shown_by: 0.1,
};

/// The flash lights the world this far (m) for a bolt.
const FLASH_REACH: f32 = 2.0;
const FLASH_BRIGHTNESS: f32 = 1.2;
const FLASH_SECS: f32 = 0.12;

pub fn plugin(app: &mut App) {
    app.init_resource::<HitAssets>()
        .init_resource::<UnseenBoltDamage>()
        .add_message::<ShotLanded>()
        .add_systems(Update, (detect_landed_shots, show_landed_shots).chain());
}

/// A shot landing on something, once per shot.
#[derive(Message, Clone, Copy, Debug)]
pub struct ShotLanded {
    pub target: Entity,
    pub surface: HitSurface,
    pub kind: ProjectileKind,
    /// Where (world space): on a shield, where the shot crossed its outline.
    pub at: Vec2,
    /// The way the shot flew.
    pub direction: Dir2,
    /// Differs between shots, for the effects' variation.
    pub seed: u32,
}

/// What a hit's damage comes off.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DamageLayer {
    Shield,
    /// The body's own health, with its parts.
    Body,
}

/// How long (s) a landed bolt's damage may take to arrive: a lost packet's resend.
const DAMAGE_ARRIVES_WITHIN_SECS: f32 = 0.5;

/// The bolts that landed but whose damage the client hasn't seen yet, by what they hit, with
/// when (s) the last one landed. Not shells and rockets: what they do is their blast's.
#[derive(Resource, Default)]
pub struct UnseenBoltDamage(HashMap<(Entity, DamageLayer), f32>);

impl UnseenBoltDamage {
    fn landed(&mut self, shot: &ShotLanded, now: f32) {
        self.0
            .retain(|_, landed| now - *landed <= DAMAGE_ARRIVES_WITHIN_SECS);
        let layer = match shot.surface {
            HitSurface::Shield => DamageLayer::Shield,
            HitSurface::Hull | HitSurface::Rock => DamageLayer::Body,
        };
        match shot.kind {
            ProjectileKind::Bolt | ProjectileKind::Charged { .. } | ProjectileKind::Ion => {
                self.0.insert((shot.target, layer), now);
            }
            ProjectileKind::Shell | ProjectileKind::Rocket | ProjectileKind::EmpRocket => {}
        }
    }

    /// Whether a loss of `target` seen at `now` is that of bolts that landed on it, which
    /// [`ShotLanded`] told of. It accounts for all of them: their losses can arrive as one.
    pub fn explains_loss(&mut self, target: Entity, layer: DamageLayer, now: f32) -> bool {
        self.0
            .remove(&(target, layer))
            .is_some_and(|landed| now - landed <= DAMAGE_ARRIVES_WITHIN_SECS)
    }
}

pub(crate) fn detect_landed_shots(
    hits: Query<(Entity, &ProjectileHit, &Position), Added<ProjectileHit>>,
    shielded: Query<(&Position, &Transform, &ShieldOutline)>,
    time: Res<Time>,
    mut unseen_damage: ResMut<UnseenBoltDamage>,
    mut landed: MessageWriter<ShotLanded>,
) {
    for (entity, hit, position) in &hits {
        let at = match (hit.surface, shielded.get(hit.target)) {
            (HitSurface::Shield, Ok((center, transform, outline))) => onto_shield(
                position.0,
                hit.direction,
                center.0,
                transform.rotation,
                outline,
            ),
            _ => position.0,
        };
        let shot = ShotLanded {
            target: hit.target,
            surface: hit.surface,
            kind: hit.kind,
            at,
            direction: hit.direction,
            seed: entity.to_bits() as u32 ^ at.x.to_bits() ^ at.y.to_bits().rotate_left(16),
        };
        unseen_damage.landed(&shot, time.elapsed_secs());
        landed.write(shot);
    }
}

#[derive(Resource)]
pub(crate) struct HitAssets {
    shield_sparks: Handle<EffectAsset>,
    hull_sparks: Handle<EffectAsset>,
    rock_sparks: Handle<EffectAsset>,
    dust: DustAsset,
    chip_sparks: Handle<EffectAsset>,
    chip_dust: DustAsset,
    drill_dust: [DustAsset; 2],
    damage_smoke: DustAsset,
    /// The media grid, which the dust reads.
    light: Vec<Handle<Image>>,
}

/// The effect of a [`DustThrow`].
struct DustAsset {
    effect: Handle<EffectAsset>,
    /// The longest its particles last (s).
    lifetime: f32,
}

impl DustAsset {
    fn new(throw: &DustThrow, effects: &mut Assets<EffectAsset>) -> Self {
        Self {
            effect: effects.add(dust_effect(throw)),
            lifetime: throw.lifetime.1,
        }
    }
}

impl FromWorld for HitAssets {
    fn from_world(world: &mut World) -> Self {
        let light = vec![world.resource::<MediaGrid>().light.clone()];
        let mut effects = world.resource_mut::<Assets<EffectAsset>>();
        Self {
            shield_sparks: effects.add(spark_effect(HitSurface::Shield, None)),
            hull_sparks: effects.add(spark_effect(HitSurface::Hull, None)),
            rock_sparks: effects.add(spark_effect(HitSurface::Rock, None)),
            dust: DustAsset::new(&HIT_DUST, &mut effects),
            chip_sparks: effects.add(spark_effect(HitSurface::Rock, Some(CHIP_SPARK_PARTICLES))),
            chip_dust: DustAsset::new(&CHIP_DUST, &mut effects),
            drill_dust: [&DRILL_PUFFS, &DRILL_MOTES]
                .map(|throw| DustAsset::new(throw, &mut effects)),
            damage_smoke: DustAsset::new(&DAMAGE_SMOKE, &mut effects),
            light,
        }
    }
}

impl HitAssets {
    fn sparks(&self, surface: HitSurface) -> &Handle<EffectAsset> {
        match surface {
            HitSurface::Shield => &self.shield_sparks,
            HitSurface::Hull => &self.hull_sparks,
            HitSurface::Rock => &self.rock_sparks,
        }
    }
}

/// Each hit in the views whose player sees where it landed: on a ship (or anything else that
/// hides in the dark), only if they see that, as a hit never reveals a ship (PLAN §7.4); on
/// rocks and derelicts, which are always visible, if they have line of sight to the spot.
fn show_landed_shots(
    mut landed: MessageReader<ShotLanded>,
    targets: Query<(Has<Observable>, Option<&AsteroidShape>)>,
    shields: Query<&Shield>,
    ships: Query<&Position>,
    sight: LocalSight,
    spatial: SpatialQuery,
    sections: Query<(), With<CrossSection>>,
    assets: Res<HitAssets>,
    mut commands: Commands,
) {
    for hit in landed.read() {
        let target = targets.get(hit.target).ok();
        let outward = -*hit.direction;
        let at = hit.at;
        let seeing = match target {
            Some((true, _)) => sight.layers_drawing(hit.target),
            Some((false, _)) | None => {
                let target_filter = SpatialQueryFilter::from_excluded_entities([hit.target]);
                sight.layers_where(|view: &PlayerView| {
                    ships.get(view.ship).is_ok_and(|ship| {
                        !blocked_by_cross_section(
                            &spatial,
                            &sections,
                            ship.0,
                            at + outward * 0.3,
                            &target_filter,
                        )
                    })
                })
            }
        };
        if seeing == RenderLayers::none() {
            continue;
        }
        let z = match target {
            Some((_, Some(_))) => ROCK_HIT_Z,
            Some(_) | None => HIT_Z,
        };
        let strength = match hit.kind {
            ProjectileKind::Bolt => 1.0,
            ProjectileKind::Charged { charge } => 1.0 + (FULL_CHARGE_STRENGTH - 1.0) * charge,
            ProjectileKind::Ion => ION_STRENGTH,
            // Its explosion is the big show.
            ProjectileKind::Shell | ProjectileKind::Rocket | ProjectileKind::EmpRocket => 1.0,
        };
        // How far the shield it struck is from full: 0 off a hull or rock.
        let weakness = match (hit.surface, shields.get(hit.target)) {
            (HitSurface::Shield, Ok(shield)) => 1.0 - shield.fraction(),
            _ => 0.0,
        };
        let strength = strength * (1.0 + WEAK_SHIELD_EXTRA_STRENGTH * weakness);
        let seed = hit.seed;
        spawn_hit(
            &mut commands,
            &assets,
            hit.surface,
            at.extend(z),
            outward,
            strength,
            seed,
            seeing.clone(),
        );
        for extra in 1..=(WEAK_SHIELD_EXTRA_SPARKS * weakness).round() as u32 {
            let sparks = spawn_shield_sparks(
                &mut commands,
                &assets,
                at.extend(z),
                outward,
                strength,
                seed.rotate_left(extra * 5),
            );
            commands.entity(sparks).insert(seeing.clone());
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_hit(
    commands: &mut Commands,
    assets: &HitAssets,
    surface: HitSurface,
    at: Vec3,
    outward: Vec2,
    strength: f32,
    seed: u32,
    layers: RenderLayers,
) {
    let transform = Transform::from_translation(at);
    let properties = || {
        EffectProperties::default().with_properties([
            (DIRECTION_PROPERTY.to_string(), outward.into()),
            (STRENGTH_PROPERTY.to_string(), strength.into()),
        ])
    };
    commands.spawn((
        Name::new("Hit sparks"),
        ParticleEffect {
            handle: assets.sparks(surface).clone(),
            prng_seed: Some(seed),
        },
        properties(),
        transform,
        layers.clone(),
        ExpiresAfter(Timer::from_seconds(SPARK_LIFETIME_MAX, TimerMode::Once)),
    ));
    match surface {
        HitSurface::Shield => {}
        HitSurface::Hull | HitSurface::Rock => {
            spawn_dust(
                commands,
                assets,
                &assets.dust,
                transform,
                properties(),
                seed,
                layers.clone(),
            );
        }
    }
    let brightness = FLASH_BRIGHTNESS * strength;
    commands.spawn((
        Name::new("Hit flash"),
        LightPool {
            radius: FLASH_REACH * strength,
            brightness,
            color: flash_color(surface),
        },
        FadingFlash {
            peak: brightness,
            age: 0.0,
            duration: FLASH_SECS,
        },
        // Out from the surface, so it lights the hit side.
        transform.with_translation(at + (outward * 0.3).extend(0.0)),
        // A view only gets the flashes its player sees.
        layers,
        ExpiresAfter(Timer::from_seconds(FLASH_SECS, TimerMode::Once)),
    ));
}

/// A burst of shield sparks thrown along `outward` (a unit vector, world space), on its own:
/// for more of them where a weak shield is hit, and all round a breaking one. Without
/// render layers, for the caller to place it in the views that see it.
pub(crate) fn spawn_shield_sparks(
    commands: &mut Commands,
    assets: &HitAssets,
    at: Vec3,
    outward: Vec2,
    strength: f32,
    seed: u32,
) -> Entity {
    spawn_sparks(
        commands,
        assets,
        HitSurface::Shield,
        at,
        outward,
        strength,
        seed,
    )
}

/// A burst of sparks off a `surface`, on its own (no dust or flash): for what wears at a
/// surface without a shot, like a mining laser's beam. Without render layers, like
/// [`spawn_shield_sparks`].
pub(crate) fn spawn_sparks(
    commands: &mut Commands,
    assets: &HitAssets,
    surface: HitSurface,
    at: Vec3,
    outward: Vec2,
    strength: f32,
    seed: u32,
) -> Entity {
    commands
        .spawn((
            Name::new("Sparks"),
            ParticleEffect {
                handle: assets.sparks(surface).clone(),
                prng_seed: Some(seed),
            },
            EffectProperties::default().with_properties([
                (DIRECTION_PROPERTY.to_string(), outward.into()),
                (STRENGTH_PROPERTY.to_string(), strength.into()),
            ]),
            Transform::from_translation(at),
            ExpiresAfter(Timer::from_seconds(SPARK_LIFETIME_MAX, TimerMode::Once)),
        ))
        .id()
}

/// Dust and sparks where a chip comes off a rock, thrown along `outward` (a unit vector),
/// further the bigger the chip (`strength`, 1 for the smallest).
pub(crate) fn spawn_chip_burst(
    commands: &mut Commands,
    assets: &HitAssets,
    at: Vec3,
    outward: Vec2,
    strength: f32,
    seed: u32,
    layers: RenderLayers,
) {
    let transform = Transform::from_translation(at);
    let properties = || {
        EffectProperties::default().with_properties([
            (DIRECTION_PROPERTY.to_string(), outward.into()),
            (STRENGTH_PROPERTY.to_string(), strength.into()),
        ])
    };
    commands.spawn((
        Name::new("Chip sparks"),
        ParticleEffect {
            handle: assets.chip_sparks.clone(),
            prng_seed: Some(seed),
        },
        properties(),
        transform,
        layers.clone(),
        ExpiresAfter(Timer::from_seconds(SPARK_LIFETIME_MAX, TimerMode::Once)),
    ));
    spawn_dust(
        commands,
        assets,
        &assets.chip_dust,
        transform,
        properties(),
        seed,
        layers,
    );
}

/// Dust and sparks where a drill bites a rock at `at`, thrown out along `outward` (a unit
/// vector): bigger than a chip's, to show from afar that something drills there.
pub(crate) fn spawn_drill_dust(
    commands: &mut Commands,
    assets: &HitAssets,
    at: Vec2,
    outward: Vec2,
    seed: u32,
    layers: RenderLayers,
) {
    let sparks = spawn_sparks(
        commands,
        assets,
        HitSurface::Rock,
        at.extend(ROCK_HIT_Z),
        outward,
        1.0,
        seed,
    );
    commands.entity(sparks).insert(layers.clone());
    for (index, dust) in assets.drill_dust.iter().enumerate() {
        spawn_dust(
            commands,
            assets,
            dust,
            Transform::from_translation(at.extend(DRILL_DUST_Z)),
            EffectProperties::default().with_properties([
                (DIRECTION_PROPERTY.to_string(), outward.into()),
                (STRENGTH_PROPERTY.to_string(), 1.0.into()),
            ]),
            seed.rotate_left(index as u32 * 7),
            layers.clone(),
        );
    }
}

/// Dust shaken off where a docking arm closes on a hull at `at`, thrown out along `outward`
/// (a unit vector).
pub(crate) fn spawn_docking_dust(
    commands: &mut Commands,
    assets: &HitAssets,
    at: Vec3,
    outward: Vec2,
    seed: u32,
) {
    for (index, dust) in assets.drill_dust.iter().enumerate() {
        spawn_dust(
            commands,
            assets,
            dust,
            Transform::from_translation(at),
            EffectProperties::default().with_properties([
                (DIRECTION_PROPERTY.to_string(), outward.into()),
                (STRENGTH_PROPERTY.to_string(), 1.0.into()),
            ]),
            seed.rotate_left(index as u32 * 7),
            RenderLayers::default(),
        );
    }
}

/// Smoke where a grenade launcher fires, or gas venting from a dead ship: dust like a chip's,
/// blown out along `direction` (a unit vector).
pub(crate) fn spawn_muzzle_smoke(
    commands: &mut Commands,
    assets: &HitAssets,
    at: Vec3,
    direction: Vec2,
    seed: u32,
    layers: RenderLayers,
) {
    let properties = EffectProperties::default().with_properties([
        (DIRECTION_PROPERTY.to_string(), direction.into()),
        (STRENGTH_PROPERTY.to_string(), MUZZLE_SMOKE_STRENGTH.into()),
    ]);
    spawn_dust(
        commands,
        assets,
        &assets.chip_dust,
        Transform::from_translation(at),
        properties,
        seed,
        layers,
    );
}

/// A puff of smoke off a damaged part of a ship, drifting along `direction` (a unit
/// vector), the more the bigger `strength`.
pub(crate) fn spawn_damage_smoke(
    commands: &mut Commands,
    assets: &HitAssets,
    at: Vec3,
    direction: Vec2,
    strength: f32,
    seed: u32,
    layers: RenderLayers,
) {
    let properties = EffectProperties::default().with_properties([
        (DIRECTION_PROPERTY.to_string(), direction.into()),
        (STRENGTH_PROPERTY.to_string(), strength.into()),
    ]);
    spawn_dust(
        commands,
        assets,
        &assets.damage_smoke,
        Transform::from_translation(at),
        properties,
        seed,
        layers,
    );
}

/// Hull sparks thrown off all round `at`, where something built breaks up, on top of its
/// `motion` (m/s).
pub(crate) fn spawn_spark_ring(
    commands: &mut Commands,
    assets: &HitAssets,
    at: Vec3,
    motion: Vec2,
    strength: f32,
    seed: u32,
    layers: RenderLayers,
) {
    let turned = decoration_random(seed)() * std::f32::consts::TAU;
    for burst in 0..SPARK_RING_BURSTS {
        let angle = turned + burst as f32 / SPARK_RING_BURSTS as f32 * std::f32::consts::TAU;
        commands.spawn((
            Name::new("Break-up sparks"),
            ParticleEffect {
                handle: assets.hull_sparks.clone(),
                prng_seed: Some(seed.rotate_left(burst * 5 + 3)),
            },
            EffectProperties::default().with_properties([
                (
                    DIRECTION_PROPERTY.to_string(),
                    Vec2::from_angle(angle).into(),
                ),
                (STRENGTH_PROPERTY.to_string(), strength.into()),
                (MOTION_PROPERTY.to_string(), motion.into()),
            ]),
            Transform::from_translation(at),
            layers.clone(),
            ExpiresAfter(Timer::from_seconds(SPARK_LIFETIME_MAX, TimerMode::Once)),
        ));
    }
}

fn spawn_dust(
    commands: &mut Commands,
    assets: &HitAssets,
    dust: &DustAsset,
    transform: Transform,
    properties: EffectProperties,
    seed: u32,
    layers: RenderLayers,
) {
    commands.spawn((
        Name::new("Hit dust"),
        ParticleEffect {
            handle: dust.effect.clone(),
            prng_seed: Some(seed.rotate_left(13)),
        },
        ReadsMediaGrid,
        properties.with_properties([(LIGHT_VIEW_PROPERTY.to_string(), 0.0.into())]),
        EffectMaterial {
            images: assets.light.clone(),
        },
        transform,
        layers,
        ExpiresAfter(Timer::from_seconds(dust.lifetime, TimerMode::Once)),
    ));
}

/// The colour of a hit's flash, on the scale of `SHIP_LIGHT_COLOR`.
fn flash_color(surface: HitSurface) -> LinearRgba {
    match surface {
        // The shield's own blue.
        HitSurface::Shield => LinearRgba::rgb(0.5, 1.2, 2.2),
        HitSurface::Hull => LinearRgba::rgb(1.8, 1.4, 0.5),
        HitSurface::Rock => LinearRgba::rgb(1.8, 1.0, 0.4),
    }
}

/// Sparks: thin streaks stretched along their velocity, like an explosion's, thrown back
/// out against the shot. A shield splashes them wider; off a hull they are yellow, off
/// rock a warmer orange, as if struck from flint. Added like light. `particles` overrides
/// the surface's usual count.
fn spark_effect(surface: HitSurface, particles: Option<f32>) -> EffectAsset {
    let writer = ExprWriter::new();
    let direction = writer.prop(writer.add_property(DIRECTION_PROPERTY, Vec2::Y.into()));
    let strength = writer.prop(writer.add_property(STRENGTH_PROPERTY, 1.0.into()));
    let motion = writer.prop(writer.add_property(MOTION_PROPERTY, Vec2::ZERO.into()));
    let random = || writer.rand(ScalarType::Float);

    let (count, spread, hot, cooling) = match surface {
        HitSurface::Shield => (
            56.0,
            1.5,
            Vec3::new(8.0, 16.0, 28.0),
            Vec3::new(1.5, 5.0, 12.0),
        ),
        HitSurface::Hull => (
            36.0,
            1.1,
            Vec3::new(24.0, 18.0, 6.0),
            Vec3::new(10.0, 5.0, 1.0),
        ),
        HitSurface::Rock => (
            18.0,
            1.1,
            Vec3::new(28.0, 14.0, 4.0),
            Vec3::new(10.0, 3.0, 0.6),
        ),
    };
    let count: f32 = particles.unwrap_or(count);
    let init_position = SetPositionSphereModifier {
        center: writer.lit(Vec3::ZERO).expr(),
        radius: writer.lit(0.04).expr(),
        dimension: ShapeDimension::Volume,
    };
    let speed = strength * (writer.lit(2.0) + random() * random() * writer.lit(9.0));
    let init_velocity = SetAttributeModifier::new(
        Attribute::VELOCITY,
        (thrown_out(&writer, direction, spread, speed)
            + motion.clone().x().vec3(motion.y(), writer.lit(0.0)))
        .expr(),
    );
    let init_age = SetAttributeModifier::new(Attribute::AGE, writer.lit(0.0).expr());
    let init_lifetime = SetAttributeModifier::new(
        Attribute::LIFETIME,
        (writer.lit(SPARK_LIFETIME_MIN)
            + random() * writer.lit(SPARK_LIFETIME_MAX - SPARK_LIFETIME_MIN))
        .expr(),
    );
    let update_drag = LinearDragModifier::new(writer.lit(7.0).expr());
    // Length follows speed, as if motion-blurred over a frame or two.
    let length = writer.attr(Attribute::VELOCITY).length() * writer.lit(0.025) + writer.lit(0.03);
    let update_size =
        SetAttributeModifier::new(Attribute::SIZE2, length.vec2(writer.lit(0.035)).expr());

    let gradient = Gradient::new()
        .with_key(0.0, hot.extend(1.0))
        .with_key(0.3, cooling.extend(1.0))
        .with_key(1.0, Vec4::ZERO);
    let name = match surface {
        HitSurface::Shield => "shield hit sparks",
        HitSurface::Hull => "hull hit sparks",
        HitSurface::Rock => "rock hit sparks",
    };
    EffectAsset::new(
        count.ceil() as u32,
        SpawnerSettings::once(count.into()),
        writer.finish(),
    )
    .with_name(name)
    .with_alpha_mode(bevy_hanabi::AlphaMode::Add)
    .init(init_position)
    .init(init_velocity)
    .init(init_age)
    .init(init_lifetime)
    .update(update_drag)
    .update(update_size)
    .render(ColorOverLifetimeModifier::new(gradient))
    .render(OrientModifier::new(OrientMode::AlongVelocity))
}

/// Dust thrown out slower than the sparks, and shaded like blast dust
/// (`crate::blast_dust`), so it shows only where light reaches it.
fn dust_effect(throw: &DustThrow) -> EffectAsset {
    let writer = ExprWriter::new();
    let direction = writer.prop(writer.add_property(DIRECTION_PROPERTY, Vec2::Y.into()));
    let strength = writer.prop(writer.add_property(STRENGTH_PROPERTY, 1.0.into()));
    let light_view = writer.prop(writer.add_property(LIGHT_VIEW_PROPERTY, 0.0.into()));
    let random = || writer.rand(ScalarType::Float);

    let init_position = SetPositionSphereModifier {
        center: writer.lit(Vec3::ZERO).expr(),
        radius: writer.lit(throw.start_radius).expr(),
        dimension: ShapeDimension::Volume,
    };
    let (slowest, fastest) = throw.speed;
    let speed = strength * (writer.lit(slowest) + random() * writer.lit(fastest - slowest));
    let init_velocity = SetAttributeModifier::new(
        Attribute::VELOCITY,
        thrown_out(&writer, direction, throw.spread, speed).expr(),
    );
    let (shortest, longest) = throw.lifetime;
    let init_lifetime = SetAttributeModifier::new(
        Attribute::LIFETIME,
        (writer.lit(shortest) + random() * writer.lit(longest - shortest)).expr(),
    );
    let (smallest, biggest) = throw.size;
    // F32_0: size at birth.
    let init_base_size = SetAttributeModifier::new(
        Attribute::F32_0,
        (writer.lit(smallest) + random() * random() * writer.lit(biggest - smallest)).expr(),
    );
    let progress = writer.attr(Attribute::AGE) / writer.attr(Attribute::LIFETIME);
    let grown = writer.lit(1.0) + progress.sqrt() * writer.lit(throw.growth - 1.0);
    let update_size = SetAttributeModifier::new(
        Attribute::SIZE,
        (writer.attr(Attribute::F32_0) * grown).expr(),
    );
    let update_drag = LinearDragModifier::new(writer.lit(throw.drag).expr());
    // F32_1: the light view, copied every frame, as `BlastDustModifier` reads it.
    let update_light_view = SetAttributeModifier::new(Attribute::F32_1, light_view.expr());
    let shading = BlastDustModifier {
        look: throw.look,
        light_view: writer.attr(Attribute::F32_1).expr(),
    };
    // rgb: the dust's albedo; a: how much of it there is.
    let amount = |share: f32| MOTE_ALBEDO.extend(share);
    let presence = Gradient::new()
        .with_key(0.0, amount(0.0))
        .with_key(throw.shown_by, amount(1.0))
        .with_key(0.5, amount(0.6))
        .with_key(1.0, amount(0.0));

    let mut module = writer.finish();
    for (name, dimension) in BLAST_DUST_TEXTURE_SLOTS {
        module.add_texture_slot(name, dimension);
    }
    EffectAsset::new(
        throw.particles.ceil() as u32,
        SpawnerSettings::once(throw.particles.into()),
        module,
    )
    .with_name(throw.name)
    .with_alpha_mode(bevy_hanabi::AlphaMode::Premultiply)
    .init(init_position)
    .init(init_velocity)
    .init(init_lifetime)
    .init(init_base_size)
    .update(update_size)
    .update(update_drag)
    .update(update_light_view)
    .render(ColorOverLifetimeModifier::new(presence))
    .render(shading)
    .render(OrientModifier::new(OrientMode::ParallelCameraDepthPlane))
}

/// A velocity of `speed` in the plane, thrown along `direction` (a unit `Vec2`) and turned
/// off it by up to `spread` (rad) either way, mostly little: the sum of two randoms leans
/// to the middle.
fn thrown_out(
    writer: &ExprWriter,
    direction: WriterExpr,
    spread: f32,
    speed: WriterExpr,
) -> WriterExpr {
    let angle = (writer.rand(ScalarType::Float) + writer.rand(ScalarType::Float) - writer.lit(1.0))
        * writer.lit(spread);
    let (cos, sin) = (angle.clone().cos(), angle.sin());
    let (x, y) = (direction.clone().x(), direction.y());
    let turned_x = x.clone() * cos.clone() - y.clone() * sin.clone();
    let turned_y = x * sin + y * cos;
    turned_x.vec3(turned_y, writer.lit(0.0)) * speed
}
