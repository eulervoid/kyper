//! Hit effects where a shot lands: a small burst of sparks thrown back out against the
//! shot, blue where a shield takes it, yellow off a hull, orange off rock; a few motes of
//! dust off hulls and rocks, lit by the light field like blast dust (a shield hit is a clean
//! energy splash); and a tiny flash in the light field. Built like the explosions
//! (`crate::explosion`), only much smaller and shorter. Presentation only.
//!
//! Triggered by the replicated `ProjectileHit` the sim leaves where a shot lands, not by its
//! `Damage` message, which can be emitted again during a rollback. Every hit shares the
//! effect assets of its surface; only its direction and strength are set per hit.

use avian2d::prelude::{Position, SpatialQuery, SpatialQueryFilter};
use bevy::{camera::visibility::RenderLayers, prelude::*};
use bevy_hanabi::{Gradient, prelude::*};
use kyper_sim::light::blocked_by_cross_section;
use kyper_sim::prelude::*;

use crate::blast_dust::{BLAST_DUST_TEXTURE_SLOTS, BlastDustForm, BlastDustModifier};
use crate::camera::PlayerView;
use crate::explosion::{ExpiresAfter, FadingFlash, LIGHT_LAYER_PROPERTY, ReadsLightField};
use crate::lighting::{LightFieldTextures, LightPool};
use crate::render::LocalSight;
use crate::shield::{ShieldOutline, onto_shield};

/// Over the ships, like the explosions.
pub(crate) const HIT_Z: f32 = 0.6;

/// Name of the effect property holding the way the sparks and dust are thrown (a unit
/// vector in the plane): straight back against the shot.
const DIRECTION_PROPERTY: &str = "direction";
/// Name of the effect property scaling how far they fly: 1 for a bolt, more for a charged
/// shot.
const STRENGTH_PROPERTY: &str = "strength";
/// How much more a fully charged shot throws than a bolt.
const FULL_CHARGE_STRENGTH: f32 = 2.5;
/// A nearly empty shield throws this many more spark bursts than a full one, this much
/// further: a weak shield splashes.
const WEAK_SHIELD_EXTRA_SPARKS: f32 = 3.0;
const WEAK_SHIELD_EXTRA_STRENGTH: f32 = 0.6;

const SPARK_LIFETIME_MIN: f32 = 0.15;
const SPARK_LIFETIME_MAX: f32 = 0.35;
const DUST_PARTICLES: f32 = 14.0;
/// Dust and sparks where a chip comes off a rock (`crate::explosion`): more of both than a
/// shot knocks off.
const CHIP_DUST_PARTICLES: f32 = 60.0;
const CHIP_SPARK_PARTICLES: f32 = 30.0;
/// How far a grenade launcher's muzzle smoke is blown, on the scale of a bolt's dust.
const MUZZLE_SMOKE_STRENGTH: f32 = 2.5;
const DUST_LIFETIME_MIN: f32 = 0.6;
const DUST_LIFETIME_MAX: f32 = 1.4;
/// Half the angle (rad) the dust spreads over, around straight back out.
const DUST_SPREAD: f32 = 1.3;

/// The flash lights the light field this far (m) for a bolt.
const FLASH_REACH: f32 = 2.0;
const FLASH_BRIGHTNESS: f32 = 1.2;
const FLASH_SECS: f32 = 0.12;

pub fn plugin(app: &mut App) {
    app.init_resource::<HitAssets>()
        .add_systems(Update, show_projectile_hits);
}

#[derive(Resource)]
pub(crate) struct HitAssets {
    shield_sparks: Handle<EffectAsset>,
    hull_sparks: Handle<EffectAsset>,
    rock_sparks: Handle<EffectAsset>,
    dust: Handle<EffectAsset>,
    chip_sparks: Handle<EffectAsset>,
    chip_dust: Handle<EffectAsset>,
    /// The light field's star and source light, which the dust reads.
    light: Vec<Handle<Image>>,
}

impl FromWorld for HitAssets {
    fn from_world(world: &mut World) -> Self {
        let textures = world.resource::<LightFieldTextures>();
        let light = vec![textures.star_light.clone(), textures.source_light.clone()];
        let mut effects = world.resource_mut::<Assets<EffectAsset>>();
        Self {
            shield_sparks: effects.add(spark_effect(HitSurface::Shield, None)),
            hull_sparks: effects.add(spark_effect(HitSurface::Hull, None)),
            rock_sparks: effects.add(spark_effect(HitSurface::Rock, None)),
            dust: effects.add(dust_effect(DUST_PARTICLES)),
            chip_sparks: effects.add(spark_effect(HitSurface::Rock, Some(CHIP_SPARK_PARTICLES))),
            chip_dust: effects.add(dust_effect(CHIP_DUST_PARTICLES)),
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

/// Each hit once, as it arrives, in the views whose player sees where it landed: on a ship
/// (or anything else that hides in the dark), only if they see that, as a hit never reveals
/// a ship (PLAN §7.4); on rocks and derelicts, which are always visible, if they have line
/// of sight to the spot.
fn show_projectile_hits(
    hits: Query<(Entity, &ProjectileHit, &Position), Added<ProjectileHit>>,
    targets: Query<(&Position, Has<Observable>, Option<&AsteroidShape>)>,
    shielded: Query<(&Transform, &Shield, Option<&ShipStats>)>,
    transport_config: Res<TransportConfig>,
    ships: Query<&Position>,
    sight: LocalSight,
    spatial: SpatialQuery,
    sections: Query<(), With<CrossSection>>,
    assets: Res<HitAssets>,
    mut commands: Commands,
) {
    for (entity, hit, position) in &hits {
        let target = targets.get(hit.target).ok();
        let outward = -*hit.direction;
        let shield = shielded.get(hit.target).ok();
        let at = match (hit.surface, target, shield) {
            (HitSurface::Shield, Some((center, ..)), Some((transform, _, ship))) => {
                let outline = ShieldOutline::of(ship, &transport_config);
                onto_shield(
                    position.0,
                    hit.direction,
                    center.0,
                    transform.rotation,
                    &outline,
                )
            }
            _ => position.0,
        };
        let seeing = match target {
            Some((_, true, _)) => sight.layers_drawing(hit.target),
            Some((_, false, _)) | None => {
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
        // Halfway up a rock's side, like the chip dust, so it isn't lost under the rock.
        let z = target
            .and_then(|(.., shape)| shape)
            .map_or(HIT_Z, |shape| shape.height * 0.5);
        let strength = match hit.kind {
            ProjectileKind::Bolt => 1.0,
            ProjectileKind::Charged { charge } => 1.0 + (FULL_CHARGE_STRENGTH - 1.0) * charge,
            // Its explosion is the big show.
            ProjectileKind::Shell => 1.0,
        };
        // How far the shield it struck is from full: 0 off a hull or rock.
        let weakness = match (hit.surface, shield) {
            (HitSurface::Shield, Some((_, shield, _))) => 1.0 - shield.fraction(),
            _ => 0.0,
        };
        let strength = strength * (1.0 + WEAK_SHIELD_EXTRA_STRENGTH * weakness);
        let seed = entity.to_bits() as u32 ^ at.x.to_bits() ^ at.y.to_bits().rotate_left(16);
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
        // The light field of a view only gets the flashes its player sees.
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

/// Smoke where a grenade launcher fires: dust like a chip's, blown out of the barrel along
/// `direction` (a unit vector).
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

fn spawn_dust(
    commands: &mut Commands,
    assets: &HitAssets,
    effect: &Handle<EffectAsset>,
    transform: Transform,
    properties: EffectProperties,
    seed: u32,
    layers: RenderLayers,
) {
    commands.spawn((
        Name::new("Hit dust"),
        ParticleEffect {
            handle: effect.clone(),
            prng_seed: Some(seed.rotate_left(13)),
        },
        ReadsLightField,
        properties.with_properties([(LIGHT_LAYER_PROPERTY.to_string(), 0.0.into())]),
        EffectMaterial {
            images: assets.light.clone(),
        },
        transform,
        layers,
        ExpiresAfter(Timer::from_seconds(DUST_LIFETIME_MAX, TimerMode::Once)),
    ));
}

/// The colour of a hit's flash, on the scale of `SIM_LIGHT_COLOR`.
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
        thrown_out(&writer, direction, spread, speed).expr(),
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

/// The few motes a shot knocks off a rock or a hull: thrown back out slower than the
/// sparks, and shaded like blast dust motes (`crate::blast_dust`), so they glint only
/// where light reaches them.
fn dust_effect(particles: f32) -> EffectAsset {
    let writer = ExprWriter::new();
    let direction = writer.prop(writer.add_property(DIRECTION_PROPERTY, Vec2::Y.into()));
    let strength = writer.prop(writer.add_property(STRENGTH_PROPERTY, 1.0.into()));
    let light_layer = writer.prop(writer.add_property(LIGHT_LAYER_PROPERTY, 0.0.into()));
    let random = || writer.rand(ScalarType::Float);

    let init_position = SetPositionSphereModifier {
        center: writer.lit(Vec3::ZERO).expr(),
        radius: writer.lit(0.05).expr(),
        dimension: ShapeDimension::Volume,
    };
    let speed = strength * (writer.lit(0.4) + random() * writer.lit(1.6));
    let init_velocity = SetAttributeModifier::new(
        Attribute::VELOCITY,
        thrown_out(&writer, direction, DUST_SPREAD, speed).expr(),
    );
    let init_lifetime = SetAttributeModifier::new(
        Attribute::LIFETIME,
        (writer.lit(DUST_LIFETIME_MIN)
            + random() * writer.lit(DUST_LIFETIME_MAX - DUST_LIFETIME_MIN))
        .expr(),
    );
    let init_size = SetAttributeModifier::new(
        Attribute::SIZE,
        (writer.lit(0.04) + random() * random() * writer.lit(0.06)).expr(),
    );
    let update_drag = LinearDragModifier::new(writer.lit(2.5).expr());
    // F32_1: the light layer, copied every frame, as `BlastDustModifier` reads it.
    let update_light_layer = SetAttributeModifier::new(Attribute::F32_1, light_layer.expr());
    let shading = BlastDustModifier {
        form: BlastDustForm::Motes,
        light_layer: writer.attr(Attribute::F32_1).expr(),
    };
    // a: how much dust there is; rgb is unused.
    let amount = |share: f32| Vec4::new(0.0, 0.0, 0.0, share);
    let presence = Gradient::new()
        .with_key(0.0, amount(0.0))
        .with_key(0.05, amount(1.0))
        .with_key(0.5, amount(0.6))
        .with_key(1.0, amount(0.0));

    let mut module = writer.finish();
    for (name, dimension) in BLAST_DUST_TEXTURE_SLOTS {
        module.add_texture_slot(name, dimension);
    }
    EffectAsset::new(
        particles.ceil() as u32,
        SpawnerSettings::once(particles.into()),
        module,
    )
    .with_name("hit dust")
    .with_alpha_mode(bevy_hanabi::AlphaMode::Premultiply)
    .init(init_position)
    .init(init_velocity)
    .init(init_lifetime)
    .init(init_size)
    .update(update_drag)
    .update(update_light_layer)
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
