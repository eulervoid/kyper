//! The burst where something small breaks up: shards flying off all round, fine motes and a
//! soft cloud, for things built also sparks and a brief flicker of their lamp. An explosion's
//! calm little sibling: no fire, no blast, so it doesn't read as something that does damage. Only a
//! transport, far bigger than the rest, goes up in an explosion on top.
//!
//! Every burst is a [`BreakupLook`]: which of the shared parts, how much of each, how big and in
//! which colours. All bursts share the same few effect assets, and what differs is set per
//! burst, so many at once cost a few entities each and no new assets.
//!
//! Triggered by the replicated `Breakup` the sim leaves where something was destroyed, not by the
//! thing's despawn: things also despawn when they leave perception, run out or the match ends.
//! Crumbling rocks have a trigger of their own (`crate::rock_dust`) and use the same parts.

use avian2d::prelude::Position;
use bevy::{camera::visibility::RenderLayers, prelude::*};
use bevy_hanabi::{Gradient, prelude::*};
use kyper_sim::prelude::*;

use crate::blast_dust::{BLAST_DUST_TEXTURE_SLOTS, BlastDustModifier, DustLook, MOTE_ALBEDO};
use crate::explosion::{
    ExpiresAfter, ExplosionAssets, FadingFlash, LIGHT_VIEW_PROPERTY, ReadsMediaGrid, ShownIn,
    StarDirection, spawn_explosion,
};
use crate::guards::GUARD_ACCENT;
use crate::hit::{HitAssets, spawn_spark_ring};
use crate::lighting::{LightPool, MediaGrid, PEACEFUL_SEARCHLIGHT_COLOR};
use crate::render::{
    COLLECTOR_LENS_LIGHT, DECOY_COLOR, GRAPPLER_LENS_LIGHT, LocalSight, PROBE_COLOR,
    SCAVENGER_LENS_LIGHT, SUBSTANCE_COLOR, SYNTHESIZER_COLOR,
};

/// Just over the plane the thing was in, so pieces that survive don't cut through the cloud.
const BREAKUP_Z: f32 = 0.4;

/// Name of the effect property holding the radius (m) of a disc as big as what broke.
const RADIUS_PROPERTY: &str = "radius";
/// Name of the effect property holding how it was moving (m/s), which everything thrown out
/// carries on.
const MOTION_PROPERTY: &str = "motion";
/// Name of the effect property holding the albedo of a part (rgb; a is 1).
const COLOR_PROPERTY: &str = "color";
/// Name of the effect property scaling the shards.
const SHARD_SCALE_PROPERTY: &str = "shard_scale";

/// Blast radius (m) of a transport's explosion, against 3 for a ship's: it covers the hull.
const TRANSPORT_BLAST_RADIUS: f32 = 7.0;

const FLASH_SECS: f32 = 0.35;
const FLASH_BRIGHTNESS: f32 = 3.0;

pub fn plugin(app: &mut App) {
    app.init_resource::<BreakupAssets>()
        .add_systems(Update, show_breakups);
}

/// What a burst is made of.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct BreakupLook {
    pub shards: Dust,
    /// Size of the shards, against bits of rock.
    pub shard_scale: f32,
    pub motes: Dust,
    pub cloud: Dust,
    pub glow: Option<Glow>,
}

/// How much of a part a burst throws out, and its colour.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Dust {
    /// Particles; no more than the part's [`max_count`](BreakupPart::max_count) show.
    pub count: f32,
    pub albedo: Vec3,
}

/// What glows as something built breaks up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Glow {
    /// How far the sparks fly: 1 as off a hull hit by a bolt.
    pub spark_strength: f32,
    /// The colour its lamp or lens goes out in, if it has one.
    pub lamp: Option<LinearRgba>,
}

/// Bare metal: paler and colder than rock.
const METAL_ALBEDO: Vec3 = Vec3::new(0.68, 0.72, 0.77);
/// What burnt out in it: darker than mineral dust.
const SOOT_ALBEDO: Vec3 = Vec3::new(0.19, 0.19, 0.2);

/// How a thing built breaks up: `amount` 1 for a drone.
pub(crate) fn wreckage(amount: f32, shard_scale: f32, lamp: Option<LinearRgba>) -> BreakupLook {
    BreakupLook {
        shards: Dust {
            count: 26.0 * amount,
            albedo: METAL_ALBEDO,
        },
        shard_scale,
        motes: Dust {
            count: 24.0 * amount,
            albedo: MOTE_ALBEDO,
        },
        cloud: Dust {
            count: 4.0 * amount.sqrt(),
            albedo: SOOT_ALBEDO,
        },
        glow: Some(Glow {
            spark_strength: 0.9 * amount.sqrt(),
            lamp,
        }),
    }
}

/// A new kind of thing chooses its look here.
fn breakup_look(of: Breakable) -> BreakupLook {
    // On the scale of a `LightPool`'s colour.
    let lamp = |color: Color| Some(color.to_linear() * 1.6);
    match of {
        Breakable::Grappler => wreckage(1.0, 1.4, Some(GRAPPLER_LENS_LIGHT.color)),
        Breakable::Scavenger => wreckage(1.0, 1.4, Some(SCAVENGER_LENS_LIGHT.color)),
        Breakable::Collector => wreckage(1.0, 1.4, Some(COLLECTOR_LENS_LIGHT.color)),
        Breakable::GuardScout => wreckage(1.0, 1.4, lamp(GUARD_ACCENT)),
        Breakable::GuardProbe => wreckage(1.0, 1.4, lamp(GUARD_ACCENT)),
        Breakable::Probe => wreckage(0.4, 0.9, lamp(PROBE_COLOR)),
        Breakable::Decoy => wreckage(0.4, 0.9, lamp(DECOY_COLOR)),
        Breakable::Canister => wreckage(0.8, 1.5, None),
        Breakable::Rig(RigKind::Mining) => {
            wreckage(1.4, 1.6, Some(crate::mining::BEACON_LIGHT.color))
        }
        Breakable::Rig(RigKind::Compressing) => {
            wreckage(1.7, 1.7, Some(crate::mining::BEACON_LIGHT.color))
        }
        Breakable::CanisterDepot => wreckage(1.4, 1.6, Some(COLLECTOR_LENS_LIGHT.color)),
        Breakable::Synthesizer => wreckage(2.4, 2.4, lamp(SYNTHESIZER_COLOR)),
        Breakable::Sentry => wreckage(1.0, 1.4, Some(PEACEFUL_SEARCHLIGHT_COLOR)),
        Breakable::ShipPart => wreckage(1.0, 1.2, None),
        // Long dead: nothing in it sparks any more.
        Breakable::DerelictShip => BreakupLook {
            glow: None,
            ..wreckage(2.1, 2.0, None)
        },
        // Its explosion lights it up.
        Breakable::Transport => wreckage(2.4, 3.0, None),
        // Its hoard glows in the substances' colour.
        Breakable::Nest => wreckage(2.1, 2.0, lamp(SUBSTANCE_COLOR)),
    }
}

/// Each break-up once, in each view once its player sees the spot: like an explosion, it lights
/// itself up. A transport's shows in every view, as the transport did, also in that of a player
/// who goes down aboard it and sees nothing any more.
fn show_breakups(
    mut breakups: Query<(Entity, &Breakup, &Position, Option<&mut ShownIn>)>,
    sight: LocalSight,
    assets: Res<BreakupAssets>,
    hit_assets: Res<HitAssets>,
    explosion_assets: Res<ExplosionAssets>,
    star: StarDirection,
    mut commands: Commands,
) {
    for (entity, breakup, position, shown_in) in &mut breakups {
        let is_transport = breakup.of == Breakable::Transport;
        let seeing = sight.layers_where(|view| is_transport || sight.draws(view, entity));
        let Some(unshown) = ShownIn::show_in_new_views(shown_in, entity, seeing, &mut commands)
        else {
            continue;
        };
        if is_transport {
            spawn_explosion(
                &mut commands,
                &explosion_assets,
                star.towards(),
                position.0,
                TRANSPORT_BLAST_RADIUS,
                entity.to_bits() as u32,
                unshown.clone(),
            );
        }
        spawn_burst(
            &mut commands,
            &assets,
            &hit_assets,
            &breakup_look(breakup.of),
            position.0,
            breakup.velocity,
            breakup.radius,
            unshown,
        );
    }
}

/// A burst where something as big as a disc of `radius` (m) broke that was moving at `velocity`
/// (m/s), in the views on `layers`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_burst(
    commands: &mut Commands,
    assets: &BreakupAssets,
    hit_assets: &HitAssets,
    look: &BreakupLook,
    at: Vec2,
    velocity: Vec2,
    radius: f32,
    layers: RenderLayers,
) {
    let seed = at.x.to_bits() ^ at.y.to_bits().rotate_left(16);
    let transform = Transform::from_translation(at.extend(BREAKUP_Z));
    for (index, (part, effect)) in assets.parts.iter().enumerate() {
        let dust = match part {
            BreakupPart::Shards => look.shards,
            BreakupPart::Motes => look.motes,
            BreakupPart::Cloud => look.cloud,
        };
        let count = dust.count.round().min(part.max_count() as f32);
        commands.spawn((
            Name::new(part.name()),
            ParticleEffect {
                handle: effect.clone(),
                prng_seed: Some(seed.rotate_left(index as u32 * 7)),
            },
            // Overrides the asset's count.
            EffectSpawner::new(&SpawnerSettings::once(count.into())),
            ReadsMediaGrid,
            EffectProperties::default().with_properties([
                (RADIUS_PROPERTY.to_string(), radius.into()),
                (MOTION_PROPERTY.to_string(), velocity.into()),
                (COLOR_PROPERTY.to_string(), dust.albedo.extend(1.0).into()),
                (SHARD_SCALE_PROPERTY.to_string(), look.shard_scale.into()),
                (LIGHT_VIEW_PROPERTY.to_string(), 0.0.into()),
            ]),
            EffectMaterial {
                images: assets.light.clone(),
            },
            transform,
            layers.clone(),
            ExpiresAfter(Timer::from_seconds(part.lifetime().1, TimerMode::Once)),
        ));
    }
    let Some(glow) = look.glow else {
        return;
    };
    spawn_spark_ring(
        commands,
        hit_assets,
        transform.translation,
        velocity,
        glow.spark_strength,
        seed,
        layers.clone(),
    );
    if let Some(color) = glow.lamp {
        commands.spawn((
            Name::new("Break-up flash"),
            LightPool {
                radius: 2.5 + 2.0 * radius,
                brightness: FLASH_BRIGHTNESS,
                color,
            },
            FadingFlash {
                peak: FLASH_BRIGHTNESS,
                age: 0.0,
                duration: FLASH_SECS,
            },
            transform,
            // A view only gets the flashes its player sees.
            layers,
            ExpiresAfter(Timer::from_seconds(FLASH_SECS, TimerMode::Once)),
        ));
    }
}

/// The parts of a burst that are dust.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BreakupPart {
    /// Tiny bits, tumbling.
    Shards,
    /// Fine specks between them.
    Motes,
    /// A few soft puffs that spread from where the thing was.
    Cloud,
}

impl BreakupPart {
    /// The most particles a burst can have of it.
    fn max_count(self) -> u32 {
        match self {
            BreakupPart::Shards => 56,
            BreakupPart::Motes => 128,
            BreakupPart::Cloud => 16,
        }
    }

    /// The shortest and longest a particle lasts (s).
    fn lifetime(self) -> (f32, f32) {
        match self {
            BreakupPart::Shards => (0.8, 1.8),
            BreakupPart::Motes => (1.0, 2.6),
            BreakupPart::Cloud => (1.8, 3.2),
        }
    }

    fn name(self) -> &'static str {
        match self {
            BreakupPart::Shards => "break-up shards",
            BreakupPart::Motes => "break-up motes",
            BreakupPart::Cloud => "break-up cloud",
        }
    }
}

#[derive(Resource)]
pub(crate) struct BreakupAssets {
    parts: [(BreakupPart, Handle<EffectAsset>); 3],
    /// The media grid, which all parts read.
    light: Vec<Handle<Image>>,
}

impl FromWorld for BreakupAssets {
    fn from_world(world: &mut World) -> Self {
        let light = vec![world.resource::<MediaGrid>().light.clone()];
        let mut effects = world.resource_mut::<Assets<EffectAsset>>();
        let parts = [BreakupPart::Cloud, BreakupPart::Motes, BreakupPart::Shards]
            .map(|part| (part, effects.add(breakup_effect(part))));
        Self { parts, light }
    }
}

fn breakup_effect(part: BreakupPart) -> EffectAsset {
    let writer = ExprWriter::new();
    let radius = writer.prop(writer.add_property(RADIUS_PROPERTY, 0.5.into()));
    let motion = writer.prop(writer.add_property(MOTION_PROPERTY, Vec2::ZERO.into()));
    let color = writer.prop(writer.add_property(COLOR_PROPERTY, Vec4::ONE.into()));
    let shard_scale = writer.prop(writer.add_property(SHARD_SCALE_PROPERTY, 1.0.into()));
    let light_view = writer.prop(writer.add_property(LIGHT_VIEW_PROPERTY, 0.0.into()));
    let random = || writer.rand(ScalarType::Float);

    // Bigger things throw everything a little further.
    let reach = writer.lit(0.7) + radius.clone() * writer.lit(0.6);
    let (speed, drag, size) = match part {
        BreakupPart::Shards => (
            reach * (writer.lit(1.5) + random() * writer.lit(6.0)),
            1.8,
            shard_scale * (writer.lit(0.14) + random() * random() * writer.lit(0.26)),
        ),
        BreakupPart::Motes => (
            reach * (writer.lit(0.3) + random() * random() * writer.lit(4.0)),
            2.0,
            writer.lit(0.05) + random() * random() * writer.lit(0.07),
        ),
        BreakupPart::Cloud => (
            reach * (writer.lit(0.1) + random() * writer.lit(1.0)),
            1.4,
            writer.lit(0.5) + radius.clone() * (writer.lit(1.2) + random() * writer.lit(0.8)),
        ),
    };
    let init_position = SetPositionSphereModifier {
        center: writer.lit(Vec3::ZERO).expr(),
        radius: (radius * writer.lit(0.6)).expr(),
        dimension: ShapeDimension::Volume,
    };
    // All round in the plane, on top of the motion of what broke.
    // `rand` draws anew each time an expression is written out, so the angle is kept in
    // F32_0, which the shards tumble on from.
    let init_angle = SetAttributeModifier::new(
        Attribute::F32_0,
        (random() * writer.lit(std::f32::consts::TAU)).expr(),
    );
    let angle = writer.attr(Attribute::F32_0);
    // The speed is random too, so it is kept as well: F32_3.
    let init_speed = SetAttributeModifier::new(Attribute::F32_3, speed.expr());
    let speed = writer.attr(Attribute::F32_3);
    let velocity_x = motion.clone().x() + angle.clone().cos() * speed.clone();
    let velocity_y = motion.y() + angle.clone().sin() * speed;
    let init_velocity = SetAttributeModifier::new(
        Attribute::VELOCITY,
        velocity_x.vec3(velocity_y, writer.lit(0.0)).expr(),
    );
    let (lifetime_min, lifetime_max) = part.lifetime();
    let init_lifetime = SetAttributeModifier::new(
        Attribute::LIFETIME,
        (writer.lit(lifetime_min) + random() * writer.lit(lifetime_max - lifetime_min)).expr(),
    );
    // F32_2: size at birth.
    let init_base_size = SetAttributeModifier::new(Attribute::F32_2, size.expr());
    let init_color = SetAttributeModifier::new(Attribute::HDR_COLOR, color.expr());
    let progress = writer.attr(Attribute::AGE) / writer.attr(Attribute::LIFETIME);
    let growth = match part {
        BreakupPart::Shards | BreakupPart::Motes => writer.lit(1.0),
        BreakupPart::Cloud => writer.lit(0.7) + progress.sqrt() * writer.lit(1.1),
    };
    let update_size = SetAttributeModifier::new(
        Attribute::SIZE,
        (writer.attr(Attribute::F32_2) * growth).expr(),
    );
    let update_drag = LinearDragModifier::new(writer.lit(drag).expr());
    // F32_1: the light view, copied every frame (the views move while the dust hangs).
    let update_light_view = SetAttributeModifier::new(Attribute::F32_1, light_view.expr());
    let shading = BlastDustModifier {
        look: match part {
            BreakupPart::Shards => DustLook::Shard,
            BreakupPart::Motes => DustLook::Mote,
            BreakupPart::Cloud => DustLook::Cloud,
        },
        light_view: writer.attr(Attribute::F32_1).expr(),
    };
    // Spin up to 8 rad/s either way, derived from the angle rather than stored.
    let spin = ((angle.clone() * writer.lit(7.31)).fract() - writer.lit(0.5)) * writer.lit(16.0);
    let rotation = (angle + spin * writer.attr(Attribute::AGE)).expr();

    // rgb: tints the burst's colour (not at all); a: how much of it there is.
    let amount = |share: f32| Vec3::ONE.extend(share);
    let presence = match part {
        // Solid until they are gone.
        BreakupPart::Shards => Gradient::new()
            .with_key(0.0, amount(1.0))
            .with_key(0.6, amount(1.0)),
        BreakupPart::Motes => Gradient::new()
            .with_key(0.0, amount(1.0))
            .with_key(0.5, amount(0.7)),
        BreakupPart::Cloud => Gradient::new()
            .with_key(0.0, amount(0.6))
            .with_key(0.08, amount(1.0))
            .with_key(0.4, amount(0.55)),
    }
    .with_key(1.0, amount(0.0));

    let mut module = writer.finish();
    for (name, dimension) in BLAST_DUST_TEXTURE_SLOTS {
        module.add_texture_slot(name, dimension);
    }
    let orient = OrientModifier::new(OrientMode::ParallelCameraDepthPlane);
    let orient = match part {
        BreakupPart::Shards => orient.with_rotation(rotation),
        // Their shading takes the sprite's axes for the world's.
        BreakupPart::Motes | BreakupPart::Cloud => orient,
    };
    let max_count = part.max_count();
    EffectAsset::new(
        max_count,
        SpawnerSettings::once((max_count as f32).into()),
        module,
    )
    .with_name(part.name())
    .with_alpha_mode(bevy_hanabi::AlphaMode::Premultiply)
    .init(init_position)
    .init(init_angle)
    .init(init_speed)
    .init(init_velocity)
    .init(init_lifetime)
    .init(init_base_size)
    .init(init_color)
    .update(update_size)
    .update(update_drag)
    .update(update_light_view)
    .render(ColorOverLifetimeModifier {
        gradient: presence,
        blend: ColorBlendMode::Modulate,
        mask: ColorBlendMask::RGBA,
    })
    .render(shading)
    .render(orient)
}
