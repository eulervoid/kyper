//! The burst where a small rock is shot to nothing or crumbles: tiny shards of rock flying off
//! all round, fine motes, and a soft cloud that spreads and thins out. An explosion's calm
//! little sibling: no fire, no flash, no sparks beyond those of the hit itself (`crate::hit`).
//!
//! Presentation only: the client works it out from the rock's despawn. While a match runs, a
//! rock only despawns when it breaks (rocks are always sent to network clients, and only the
//! server breaks them). Every burst shares the three effect assets; only the particle counts,
//! the size and the motion are set per burst, so many rocks breaking at once cost three
//! entities each and no new assets.

use avian2d::prelude::{LinearVelocity, Position, Rotation, SpatialQuery, SpatialQueryFilter};
use bevy::{camera::visibility::RenderLayers, prelude::*};
use bevy_hanabi::{Gradient, prelude::*};
use kyper_sim::asteroid::AsteroidFieldConfig;
use kyper_sim::light::blocked_by_cross_section;
use kyper_sim::prelude::*;

use crate::blast_dust::{BLAST_DUST_TEXTURE_SLOTS, BlastDustModifier, DustLook};
use crate::camera::PlayerView;
use crate::explosion::{ExpiresAfter, LIGHT_VIEW_PROPERTY, ReadsMediaGrid};
use crate::lighting::MediaGrid;
use crate::render::LocalSight;

/// Just over the plane the rock was in, so pieces that survive don't cut through the cloud.
const ROCK_DUST_Z: f32 = 0.4;

/// Name of the effect property holding the radius (m) of a disc as big as the rock that
/// crumbled.
const RADIUS_PROPERTY: &str = "radius";
/// Name of the effect property holding how the rock was moving (m/s), which everything
/// thrown out carries on.
const MOTION_PROPERTY: &str = "motion";
/// How far (m) past the rock's edge the cloud surely spreads: enough to show from behind a
/// surviving piece.
const CLOUD_SPREAD: f32 = 1.0;

pub fn plugin(app: &mut App) {
    app.init_resource::<RockDustAssets>()
        .add_message::<CrumbledRock>()
        .add_observer(note_crumbled_rock)
        .add_systems(Update, show_rock_dust.run_if(in_state(MatchState::Running)));
}

/// A small rock that just despawned.
#[derive(Message)]
struct CrumbledRock {
    position: Vec2,
    /// m/s.
    velocity: Vec2,
    /// m².
    area: f32,
}

/// Bigger rocks split in two instead. Shown later in the frame: the match's end and leaving a
/// server despawn all rocks too, but by then the match has ended or the ships are gone as well,
/// so no view sees the spot.
fn note_crumbled_rock(
    trigger: On<Despawn<Asteroid>>,
    rocks: Query<(&AsteroidShape, &Position, &Rotation, &LinearVelocity)>,
    config: Res<AsteroidFieldConfig>,
    mut crumbled: MessageWriter<CrumbledRock>,
) {
    let Ok((shape, position, rotation, velocity)) = rocks.get(trigger.entity) else {
        return;
    };
    let area = shape.area();
    if area < config.crumble_area {
        crumbled.write(CrumbledRock {
            position: position.0 + *rotation * shape.centroid(),
            velocity: velocity.0,
            area,
        });
    }
}

/// The three parts of a burst.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RockDustPart {
    /// Tiny bits of rock, tumbling.
    Shards,
    /// Fine specks between them.
    Motes,
    /// A few soft puffs that spread from where the rock was.
    Cloud,
}

/// How many particles a part throws out.
struct ParticleCount {
    /// However small the rock.
    base: f32,
    /// More for every m² of it.
    per_area: f32,
    max: u32,
}

impl ParticleCount {
    fn of(&self, area: f32) -> f32 {
        (self.base + self.per_area * area)
            .round()
            .min(self.max as f32)
    }
}

impl RockDustPart {
    fn particle_count(self) -> ParticleCount {
        match self {
            RockDustPart::Shards => ParticleCount {
                base: 12.0,
                per_area: 14.0,
                max: 56,
            },
            RockDustPart::Motes => ParticleCount {
                base: 24.0,
                per_area: 36.0,
                max: 128,
            },
            RockDustPart::Cloud => ParticleCount {
                base: 6.0,
                per_area: 3.0,
                max: 16,
            },
        }
    }

    /// The shortest and longest a particle lasts (s).
    fn lifetime(self) -> (f32, f32) {
        match self {
            RockDustPart::Shards => (0.8, 1.8),
            RockDustPart::Motes => (1.0, 2.6),
            RockDustPart::Cloud => (1.8, 3.2),
        }
    }

    fn name(self) -> &'static str {
        match self {
            RockDustPart::Shards => "rock dust shards",
            RockDustPart::Motes => "rock dust motes",
            RockDustPart::Cloud => "rock dust cloud",
        }
    }
}

#[derive(Resource)]
struct RockDustAssets {
    parts: [(RockDustPart, Handle<EffectAsset>); 3],
    /// The media grid, which all parts read.
    light: Vec<Handle<Image>>,
}

impl FromWorld for RockDustAssets {
    fn from_world(world: &mut World) -> Self {
        let light = vec![world.resource::<MediaGrid>().light.clone()];
        let mut effects = world.resource_mut::<Assets<EffectAsset>>();
        let parts = [
            RockDustPart::Cloud,
            RockDustPart::Motes,
            RockDustPart::Shards,
        ]
        .map(|part| (part, effects.add(rock_dust_effect(part))));
        Self { parts, light }
    }
}

/// Each burst once, in the views whose ship has line of sight to where the
/// rock was: to its middle or to where the cloud spreads on either side, as a surviving piece
/// right in front may hide the middle.
fn show_rock_dust(
    mut crumbled: MessageReader<CrumbledRock>,
    sight: LocalSight,
    ships: Query<&Position>,
    spatial: SpatialQuery,
    sections: Query<(), With<CrossSection>>,
    assets: Res<RockDustAssets>,
    mut commands: Commands,
) {
    for rock in crumbled.read() {
        let at = rock.position;
        let radius = (rock.area / std::f32::consts::PI).sqrt();
        let seeing = sight.layers_where(|view: &PlayerView| {
            ships.get(view.ship).is_ok_and(|ship| {
                let side = (at - ship.0).normalize_or_zero().perp() * (radius + CLOUD_SPREAD);
                [Vec2::ZERO, side, -side].into_iter().any(|offset| {
                    !blocked_by_cross_section(
                        &spatial,
                        &sections,
                        ship.0,
                        at + offset,
                        &SpatialQueryFilter::from_excluded_entities([view.ship]),
                    )
                })
            })
        });
        if seeing == RenderLayers::none() {
            continue;
        }
        let seed = at.x.to_bits() ^ at.y.to_bits().rotate_left(16);
        for (index, (part, effect)) in assets.parts.iter().enumerate() {
            let count = part.particle_count().of(rock.area);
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
                    (MOTION_PROPERTY.to_string(), rock.velocity.into()),
                    (LIGHT_VIEW_PROPERTY.to_string(), 0.0.into()),
                ]),
                EffectMaterial {
                    images: assets.light.clone(),
                },
                Transform::from_translation(at.extend(ROCK_DUST_Z)),
                seeing.clone(),
                ExpiresAfter(Timer::from_seconds(part.lifetime().1, TimerMode::Once)),
            ));
        }
    }
}

fn rock_dust_effect(part: RockDustPart) -> EffectAsset {
    let writer = ExprWriter::new();
    let radius = writer.prop(writer.add_property(RADIUS_PROPERTY, 0.5.into()));
    let motion = writer.prop(writer.add_property(MOTION_PROPERTY, Vec2::ZERO.into()));
    let light_view = writer.prop(writer.add_property(LIGHT_VIEW_PROPERTY, 0.0.into()));
    let random = || writer.rand(ScalarType::Float);

    // Bigger rocks throw everything a little further.
    let reach = writer.lit(0.7) + radius.clone() * writer.lit(0.6);
    let (speed, drag, size) = match part {
        RockDustPart::Shards => (
            reach * (writer.lit(1.5) + random() * writer.lit(6.0)),
            1.8,
            writer.lit(0.14) + random() * random() * writer.lit(0.26),
        ),
        RockDustPart::Motes => (
            reach * (writer.lit(0.3) + random() * random() * writer.lit(4.0)),
            2.0,
            writer.lit(0.05) + random() * random() * writer.lit(0.07),
        ),
        RockDustPart::Cloud => (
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
    // All round in the plane, on top of the rock's own motion.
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
    let progress = writer.attr(Attribute::AGE) / writer.attr(Attribute::LIFETIME);
    let growth = match part {
        RockDustPart::Shards | RockDustPart::Motes => writer.lit(1.0),
        RockDustPart::Cloud => writer.lit(0.7) + progress.sqrt() * writer.lit(1.1),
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
            RockDustPart::Shards => DustLook::Shard,
            RockDustPart::Motes => DustLook::Mote,
            RockDustPart::Cloud => DustLook::Cloud,
        },
        light_view: writer.attr(Attribute::F32_1).expr(),
    };
    // Spin up to 8 rad/s either way, derived from the angle rather than stored.
    let spin = ((angle.clone() * writer.lit(7.31)).fract() - writer.lit(0.5)) * writer.lit(16.0);
    let rotation = (angle + spin * writer.attr(Attribute::AGE)).expr();

    // a: how much dust there is; rgb is unused.
    let amount = |share: f32| Vec4::new(0.0, 0.0, 0.0, share);
    let presence = match part {
        // Solid until they are gone.
        RockDustPart::Shards => Gradient::new()
            .with_key(0.0, amount(1.0))
            .with_key(0.6, amount(1.0)),
        RockDustPart::Motes => Gradient::new()
            .with_key(0.0, amount(1.0))
            .with_key(0.5, amount(0.7)),
        RockDustPart::Cloud => Gradient::new()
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
        RockDustPart::Shards => orient.with_rotation(rotation),
        // Their shading takes the sprite's axes for the world's.
        RockDustPart::Motes | RockDustPart::Cloud => orient,
    };
    let max_count = part.particle_count().max;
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
    .update(update_size)
    .update(update_drag)
    .update(update_light_view)
    .render(ColorOverLifetimeModifier::new(presence))
    .render(shading)
    .render(orient)
}
