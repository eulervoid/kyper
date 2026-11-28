//! Explosions where ships are destroyed and where the sim's `Explosion`s (mines, seekers) go off,
//! the dust puff and debris where a chip comes off an asteroid, and the flash where a transport
//! warps out at the arena edge. Presentation only.
//!
//! Each blast is three parts:
//! - a fireball of GPU particles (`bevy_hanabi`) that starts white hot, cools through orange and
//!   red and turns into dark smoke that drifts and thins out,
//! - sparks: fast, thin streaks stretched along their velocity, cooling as they slow down,
//! - a `LightFlash` in the light field, so rocks around the blast light up and cast shadows.
//!
//! Chip dust, debris and warp-outs are simple meshes whose glow material fades out (`Fading`).
//!
//! Triggered by replicated state (`ShipInactive::Destroyed` being added, `Explosion` and
//! `WarpOut` entities, an `AsteroidShape` gaining a cut), not by sim messages, which can be
//! emitted again during a rollback.

use avian2d::prelude::{Position, Rotation, SpatialQuery};
use bevy::{
    asset::RenderAssetUsages,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};
use bevy_hanabi::{Gradient, prelude::*};
use kyper_sim::geometry::{clip_half_plane, polygon_area, polygon_centroid};
use kyper_sim::light::blocked_by_occluder;
use kyper_sim::prelude::*;
use noise::{Fbm, MultiFractal, NoiseFn, Perlin};

use crate::lighting::{GlowMaterial, LightFieldTextures, LightFlash};
use crate::render::LocalSight;
use crate::{GameState, LocalShip};

/// Above the ships and beams, so the fireball covers the wreck.
const EXPLOSION_Z: f32 = 0.6;
/// Blast radius of a ship explosion. Sim explosions use their own blast radius.
const SHIP_BLAST_RADIUS: f32 = 3.0;

/// Name of the effect property that scales an effect to its blast radius.
const RADIUS_PROPERTY: &str = "radius";
/// Name of the fireball's property holding the unit vector towards the star, which shades
/// its smoke.
const TOWARDS_STAR_PROPERTY: &str = "towards_star";
/// Smoke shading: light on the side facing away from the star, and full on the side facing it.
const SMOKE_AMBIENT: f32 = 0.12;
const SMOKE_KEY_LIGHT: f32 = 2.6;

const FIRE_PARTICLES: f32 = 72.0;
const FIRE_LIFETIME_MIN: f32 = 1.4;
const FIRE_LIFETIME_MAX: f32 = 3.2;
const SPARK_PARTICLES: f32 = 70.0;
const SPARK_LIFETIME_MIN: f32 = 0.3;
const SPARK_LIFETIME_MAX: f32 = 1.1;

/// The flash lights the light field out to this many blast radii.
const FLASH_REACH: f32 = 2.5;
const FLASH_BRIGHTNESS: f32 = 5.0;
const FLASH_SECS: f32 = 0.6;
/// Warm, against the white of ship lights.
const FLASH_COLOR: LinearRgba = LinearRgba::rgb(1.6, 0.85, 0.4);

/// Sprites in the puff atlas, along each side.
const PUFF_GRID: u32 = 2;
const PUFF_TEXELS: u32 = 128;

/// Dust glows faintly in the dark and brightly where the star or a light reaches it.
const DUST_COLOR: LinearRgba = LinearRgba::rgb(0.03, 0.028, 0.025);
const DUST_LIT_COLOR: LinearRgba = LinearRgba::rgb(0.35, 0.32, 0.28);
const DUST_SECS: f32 = 1.4;
const DEBRIS_COLOR: LinearRgba = LinearRgba::rgb(0.06, 0.055, 0.05);
const DEBRIS_LIT_COLOR: LinearRgba = LinearRgba::rgb(0.7, 0.64, 0.58);
const DEBRIS_SECS: f32 = 0.9;
const WARP_SECS: f32 = 0.5;
const WARP_FLASH_RADIUS: f32 = 7.0;
const WARP_COLOR: LinearRgba = LinearRgba::rgb(3.0, 4.5, 8.0);
/// The streak shoots this far (m) on from the edge, the way the transport flew.
const WARP_STREAK_LENGTH: f32 = 45.0;
const WARP_STREAK_WIDTH: f32 = 4.0;

pub fn plugin(app: &mut App) {
    app.add_plugins(HanabiPlugin)
        .init_resource::<ExplosionAssets>()
        .add_observer(explode_destroyed_ship)
        .add_systems(
            Update,
            (show_sim_explosions, show_chip_dust, show_warp_outs, fade_flashes, expire_effects, fade_meshes, move_shards),
        );
}

#[derive(Resource)]
struct ExplosionAssets {
    fire: Handle<EffectAsset>,
    sparks: Handle<EffectAsset>,
    /// Soft, noisy puffs the fireball particles are drawn with.
    puffs: Handle<Image>,
    /// Chip dust and the warp flash.
    disc: Handle<Mesh>,
    /// Chip debris.
    shard: Handle<Mesh>,
    /// The warp streak.
    streak: Handle<Mesh>,
}

impl FromWorld for ExplosionAssets {
    fn from_world(world: &mut World) -> Self {
        let puffs = world.resource_mut::<Assets<Image>>().add(puff_atlas());
        let mut effects = world.resource_mut::<Assets<EffectAsset>>();
        let (fire, sparks) = (effects.add(fire_effect()), effects.add(spark_effect()));
        let mut meshes = world.resource_mut::<Assets<Mesh>>();
        Self {
            fire,
            sparks,
            puffs,
            disc: meshes.add(Circle::new(1.0).mesh().resolution(32)),
            shard: meshes.add(Triangle2d::new(Vec2::new(0.0, 0.4), Vec2::new(-0.1, -0.3), Vec2::new(0.1, -0.3))),
            // Unit length from its base, which sits at the origin; tapering to a point.
            streak: meshes.add(Triangle2d::new(Vec2::new(-0.5, 0.0), Vec2::new(0.5, 0.0), Vec2::new(0.0, 1.0))),
        }
    }
}

/// Despawns a finished effect once its longest-lived particle is gone. Gone with the match at
/// the latest.
#[derive(Component)]
#[require(DespawnOnExit<GameState> = DespawnOnExit(GameState::Match))]
struct ExpiresAfter(Timer);

/// Fades a `LightFlash` out from `peak`.
#[derive(Component)]
struct FadingFlash {
    peak: f32,
    age: f32,
}

/// Fades its material from `color` to black over `duration`, then despawns. Gone with the
/// match at the latest.
#[derive(Component)]
#[require(DespawnOnExit<GameState> = DespawnOnExit(GameState::Match))]
struct Fading {
    material: Handle<GlowMaterial>,
    color: LinearRgba,
    /// Added where light reaches; black for self-lit effects.
    lit_color: LinearRgba,
    age: f32,
    duration: f32,
    kind: FadingKind,
}

enum FadingKind {
    /// Grows quickly to `radius` while it fades.
    Flash { radius: f32 },
    Shards,
    Dust { radius: f32 },
    /// Shoots out to `length` while it narrows.
    Streak { length: f32 },
}

/// Marks a sim `Explosion` or `WarpOut` whose effect has been shown.
#[derive(Component)]
struct Shown;

/// A shard (or dust cloud) drifting off, slowing down.
#[derive(Component)]
struct Shard {
    velocity: Vec2,
    spin: f32,
}

/// Only for ships the local players could see right before they died: the hidden ones
/// already have `Visibility::Hidden` from `render::apply_sight`, and a glow never reveals
/// a ship (PLAN §7.4).
fn explode_destroyed_ship(
    add: On<Add<ShipInactive>>,
    ships: Query<(&ShipInactive, &Visibility)>,
    assets: Res<ExplosionAssets>,
    star: StarDirection,
    mut commands: Commands,
) {
    let Ok((&inactive, visibility)) = ships.get(add.entity) else {
        return;
    };
    let at = match inactive {
        ShipInactive::Destroyed { at, .. } => at,
        ShipInactive::Aboard | ShipInactive::Extracted { .. } => return,
    };
    if *visibility == Visibility::Hidden {
        return;
    }
    let seed = add.entity.to_bits() as u32;
    spawn_explosion(&mut commands, &assets, star.towards(), at, SHIP_BLAST_RADIUS, seed);
}

/// Sim explosions (mines, seekers) once a local ship sees them: they light themselves up, so
/// that is anyone with line of sight (PLAN §7.3). A blast behind a rock stays unseen.
fn show_sim_explosions(
    explosions: Query<(Entity, &Explosion, &Position), Without<Shown>>,
    sight: LocalSight,
    assets: Res<ExplosionAssets>,
    star: StarDirection,
    mut commands: Commands,
) {
    for (entity, explosion, position) in &explosions {
        if !sight.sees(entity) {
            continue;
        }
        commands.entity(entity).insert(Shown);
        let seed = entity.to_bits() as u32;
        spawn_explosion(&mut commands, &assets, star.towards(), position.0, explosion.blast.radius, seed);
    }
}

fn spawn_explosion(
    commands: &mut Commands,
    assets: &ExplosionAssets,
    towards_star: Vec3,
    at: Vec2,
    blast_radius: f32,
    seed: u32,
) {
    // Every blast gets its own particle randomness, or all of them would look alike.
    let seed = seed ^ at.x.to_bits() ^ at.y.to_bits().rotate_left(16);
    let transform = Transform::from_translation(at.extend(EXPLOSION_Z));
    let properties = || EffectProperties::default().with_properties([(RADIUS_PROPERTY.to_string(), blast_radius.into())]);

    commands.spawn((
        Name::new("Explosion fireball"),
        ParticleEffect { handle: assets.fire.clone(), prng_seed: Some(seed) },
        properties().with_properties([(TOWARDS_STAR_PROPERTY.to_string(), towards_star.into())]),
        EffectMaterial { images: vec![assets.puffs.clone()] },
        transform,
        ExpiresAfter(Timer::from_seconds(FIRE_LIFETIME_MAX, TimerMode::Once)),
    ));
    commands.spawn((
        Name::new("Explosion sparks"),
        ParticleEffect { handle: assets.sparks.clone(), prng_seed: Some(seed.rotate_left(7)) },
        properties(),
        transform,
        ExpiresAfter(Timer::from_seconds(SPARK_LIFETIME_MAX, TimerMode::Once)),
    ));
    commands.spawn((
        Name::new("Explosion flash"),
        LightFlash { radius: blast_radius * FLASH_REACH, brightness: FLASH_BRIGHTNESS, color: FLASH_COLOR },
        FadingFlash { peak: FLASH_BRIGHTNESS, age: 0.0 },
        transform,
        ExpiresAfter(Timer::from_seconds(FLASH_SECS, TimerMode::Once)),
    ));
}

/// The sim's star, for shading.
#[derive(bevy::ecs::system::SystemParam)]
struct StarDirection<'w> {
    tick: Res<'w, SimTick>,
    config: Res<'w, LightConfig>,
}

impl StarDirection<'_> {
    /// Unit vector towards the star.
    fn towards(&self) -> Vec3 {
        let elevation = self.config.star_elevation;
        (self.config.star_direction(*self.tick) * elevation.cos()).extend(elevation.sin())
    }
}

/// The flash peaks at once and dies away quickly, with a short tail.
fn fade_flashes(time: Res<Time>, mut flashes: Query<(&mut LightFlash, &mut FadingFlash)>) {
    for (mut flash, mut fading) in &mut flashes {
        fading.age += time.delta_secs();
        let remaining = (1.0 - fading.age / FLASH_SECS).max(0.0);
        flash.brightness = fading.peak * remaining.powi(3);
    }
}

fn expire_effects(time: Res<Time>, mut effects: Query<(Entity, &mut ExpiresAfter)>, mut commands: Commands) {
    for (entity, mut expires) in &mut effects {
        if expires.0.tick(time.delta()).is_finished() {
            commands.entity(entity).despawn();
        }
    }
}

/// A transport warping out: a blue-white flash at the edge and a streak shooting on the way
/// it flew. Transports are always visible, so everyone sees it.
fn show_warp_outs(
    warps: Query<(Entity, &WarpOut, &Position), Without<Shown>>,
    assets: Res<ExplosionAssets>,
    textures: Res<LightFieldTextures>,
    mut materials: ResMut<Assets<GlowMaterial>>,
    mut commands: Commands,
) {
    for (entity, warp, position) in &warps {
        commands.entity(entity).insert(Shown);
        let material = materials.add(GlowMaterial::new(&textures, WARP_COLOR.into(), Color::BLACK, Color::BLACK));
        let at = position.0.extend(EXPLOSION_Z);
        commands.spawn((
            Name::new("Warp flash"),
            Fading { material: material.clone(), color: WARP_COLOR, lit_color: LinearRgba::BLACK, age: 0.0, duration: WARP_SECS, kind: FadingKind::Flash { radius: WARP_FLASH_RADIUS } },
            Mesh3d(assets.disc.clone()),
            MeshMaterial3d(material.clone()),
            Transform::from_translation(at).with_scale(Vec3::splat(WARP_FLASH_RADIUS * 0.3)),
        ));
        let rotation = Quat::from_rotation_z(Vec2::Y.angle_to(*warp.direction));
        commands.spawn((
            Name::new("Warp streak"),
            Fading { material: material.clone(), color: WARP_COLOR, lit_color: LinearRgba::BLACK, age: 0.0, duration: WARP_SECS, kind: FadingKind::Streak { length: WARP_STREAK_LENGTH } },
            Mesh3d(assets.streak.clone()),
            MeshMaterial3d(material),
            Transform::from_translation(at).with_rotation(rotation).with_scale(Vec3::new(WARP_STREAK_WIDTH, 0.0, 1.0)),
        ));
    }
}

/// The fireball: puffs thrown out of the centre that slow down, grow and cool from white hot
/// to smoke. Drawn premultiplied: while hot their alpha is zero, so they add light like fire;
/// as they cool their alpha rises, so the smoke darkens what is behind it.
fn fire_effect() -> EffectAsset {
    let writer = ExprWriter::new();
    let radius = writer.add_property(RADIUS_PROPERTY, SHIP_BLAST_RADIUS.into());
    let radius = writer.prop(radius);
    let random = || writer.rand(ScalarType::Float);

    let init_position = SetPositionSphereModifier {
        center: writer.lit(Vec3::ZERO).expr(),
        radius: (radius.clone() * writer.lit(0.15)).expr(),
        dimension: ShapeDimension::Volume,
    };
    let init_velocity = SetVelocitySphereModifier {
        center: writer.lit(Vec3::ZERO).expr(),
        speed: (radius.clone() * (writer.lit(0.5) + random() * writer.lit(3.0))).expr(),
    };
    // Some puffs start a little cooler, so the fireball isn't one even colour.
    let init_age = SetAttributeModifier::new(Attribute::AGE, (random() * random() * writer.lit(0.5)).expr());
    let init_lifetime = SetAttributeModifier::new(
        Attribute::LIFETIME,
        (writer.lit(FIRE_LIFETIME_MIN) + random() * writer.lit(FIRE_LIFETIME_MAX - FIRE_LIFETIME_MIN)).expr(),
    );
    // F32_0: rotation, F32_1: size at birth, F32_2: spin.
    let init_rotation = SetAttributeModifier::new(Attribute::F32_0, (random() * writer.lit(std::f32::consts::TAU)).expr());
    let init_base_size =
        SetAttributeModifier::new(Attribute::F32_1, (radius * (writer.lit(0.15) + random() * writer.lit(0.3))).expr());
    let init_spin = SetAttributeModifier::new(Attribute::F32_2, ((random() - writer.lit(0.5)) * writer.lit(1.5)).expr());
    let init_sprite = SetAttributeModifier::new(
        Attribute::SPRITE_INDEX,
        (random() * writer.lit((PUFF_GRID * PUFF_GRID) as f32)).floor().cast(ScalarType::Int).expr(),
    );

    // Billows out quickly, then hangs: grows to about twice its size at birth.
    let progress = writer.attr(Attribute::AGE) / writer.attr(Attribute::LIFETIME);
    let update_size = SetAttributeModifier::new(
        Attribute::SIZE,
        (writer.attr(Attribute::F32_1) * (writer.lit(0.6) + progress.sqrt() * writer.lit(1.6))).expr(),
    );
    let update_drag = LinearDragModifier::new(writer.lit(3.5).expr());
    let rotation = (writer.attr(Attribute::F32_0) + writer.attr(Attribute::F32_2) * writer.attr(Attribute::AGE)).expr();
    // Properties don't reach the fragment shader, so each particle keeps its own copy of the
    // star direction in F32_3..F32_5.
    let towards_star = writer.prop(writer.add_property(TOWARDS_STAR_PROPERTY, Vec3::Z.into()));
    let init_towards_star = [Attribute::F32_3, Attribute::F32_4, Attribute::F32_5]
        .into_iter()
        .zip([towards_star.clone().x(), towards_star.clone().y(), towards_star.z()])
        .map(|(attribute, component)| SetAttributeModifier::new(attribute, component.expr()));
    let towards_light =
        writer.attr(Attribute::F32_3).vec3(writer.attr(Attribute::F32_4), writer.attr(Attribute::F32_5)).expr();
    let shading = PuffShadingModifier { rotation, towards_light };

    // Premultiplied colour: (light added, opacity). HDR values bloom.
    let cooling = Gradient::new()
        .with_key(0.0, Vec4::new(5.0, 4.0, 3.0, 0.0))
        .with_key(0.05, Vec4::new(3.5, 1.8, 0.6, 0.0))
        .with_key(0.12, Vec4::new(1.4, 0.4, 0.08, 0.05))
        .with_key(0.2, Vec4::new(0.3, 0.06, 0.015, 0.3))
        .with_key(0.32, Vec4::new(0.04, 0.03, 0.024, 0.45))
        .with_key(0.7, Vec4::new(0.026, 0.025, 0.024, 0.25))
        .with_key(1.0, Vec4::ZERO);

    let mut module = writer.finish();
    module.add_texture_slot("puffs", SlotDimension::D2);

    let effect = EffectAsset::new(256, SpawnerSettings::once(FIRE_PARTICLES.into()), module)
        .with_name("explosion fireball")
        .with_alpha_mode(bevy_hanabi::AlphaMode::Premultiply)
        .init(init_position)
        .init(init_velocity)
        .init(init_age)
        .init(init_lifetime)
        .init(init_rotation)
        .init(init_base_size)
        .init(init_spin)
        .init(init_sprite);
    let effect = init_towards_star.fold(effect, |effect, init| effect.init(init));
    effect
        .update(update_size)
        .update(update_drag)
        .render(ColorOverLifetimeModifier::new(cooling))
        .render(shading)
        .render(ParticleTextureModifier { texture_slot: 0, sample_mapping: ImageSampleMapping::Modulate })
        .render(FlipbookModifier { sprite_grid_size: UVec2::splat(PUFF_GRID) })
        .render(OrientModifier::new(OrientMode::ParallelCameraDepthPlane).with_rotation(rotation))
}

/// Shades each puff as if it were a ball, so the smoke has a lit and a dark side instead of
/// looking like flat cutouts. The normal comes from where the fragment sits on its sprite,
/// turned by the particle's rotation. Only the smoke is shaded: hot gas glows by itself, and
/// while hot a puff's alpha is still near zero (premultiplied, so it adds light).
#[derive(Debug, Clone, Copy, PartialEq, Reflect)]
struct PuffShadingModifier {
    /// The particle's rotation (rad), as given to its `OrientModifier`.
    rotation: ExprHandle,
    /// Unit vector towards the light.
    towards_light: ExprHandle,
}

impl Modifier for PuffShadingModifier {
    fn context(&self) -> ModifierContext {
        ModifierContext::Render
    }

    fn as_render(&self) -> Option<&dyn RenderModifier> {
        Some(self)
    }

    fn as_render_mut(&mut self) -> Option<&mut dyn RenderModifier> {
        Some(self)
    }

    fn attributes(&self) -> std::borrow::Cow<'_, [Attribute]> {
        std::borrow::Cow::Borrowed(&[])
    }

    fn boxed_clone(&self) -> BoxedModifier {
        Box::new(*self)
    }

    fn apply(&self, _: &mut Module, _: &mut ShaderWriter) -> Result<(), ExprError> {
        Err(ExprError::TypeError("PuffShadingModifier only renders".to_string()))
    }
}

impl RenderModifier for PuffShadingModifier {
    fn apply_render(&self, module: &mut Module, context: &mut RenderContext) -> Result<(), ExprError> {
        context.set_needs_uv();
        context.set_needs_particle_fragment();
        let rotation = context.eval(module, self.rotation)?;
        let towards_light = context.eval(module, self.towards_light)?;
        // The particle quad spans (u - 0.5, 0.5 - v) along the axes the `OrientModifier`
        // turns by the rotation: x = (cos, sin), y = (sin, -cos).
        context.fragment_code += &format!(
            r#"{{
    let puff = fract(uv * {grid:.1}) - 0.5;
    let quad = vec2<f32>(puff.x, -puff.y) * 2.0;
    let angle = {rotation};
    let turn_cos = cos(angle);
    let turn_sin = sin(angle);
    let across = quad.x * vec2<f32>(turn_cos, turn_sin) + quad.y * vec2<f32>(turn_sin, -turn_cos);
    let normal = normalize(vec3<f32>(across, sqrt(max(1.0 - dot(quad, quad), 0.05))));
    let light = {ambient:.3} + {key:.3} * max(dot(normal, {towards_light}), 0.0);
    let smoke = smoothstep(0.05, 0.35, color.a);
    color = vec4<f32>(color.rgb * mix(1.0, light, smoke), color.a);
}}
"#,
            grid = PUFF_GRID as f32,
            ambient = SMOKE_AMBIENT,
            key = SMOKE_KEY_LIGHT,
        );
        Ok(())
    }

    fn boxed_render_clone(&self) -> Box<dyn RenderModifier> {
        Box::new(*self)
    }

    fn as_modifier(&self) -> &dyn Modifier {
        self
    }
}

/// Sparks: thin streaks flying out fast, stretched along their velocity, so they shorten as
/// drag slows them down. Added like light.
fn spark_effect() -> EffectAsset {
    let writer = ExprWriter::new();
    let radius = writer.add_property(RADIUS_PROPERTY, SHIP_BLAST_RADIUS.into());
    let radius = writer.prop(radius);
    let random = || writer.rand(ScalarType::Float);

    let init_position = SetPositionSphereModifier {
        center: writer.lit(Vec3::ZERO).expr(),
        radius: (radius.clone() * writer.lit(0.1)).expr(),
        dimension: ShapeDimension::Volume,
    };
    let init_velocity = SetVelocitySphereModifier {
        center: writer.lit(Vec3::ZERO).expr(),
        speed: (radius * (writer.lit(2.0) + random() * random() * writer.lit(8.0))).expr(),
    };
    let init_age = SetAttributeModifier::new(Attribute::AGE, writer.lit(0.0).expr());
    let init_lifetime = SetAttributeModifier::new(
        Attribute::LIFETIME,
        (writer.lit(SPARK_LIFETIME_MIN) + random() * writer.lit(SPARK_LIFETIME_MAX - SPARK_LIFETIME_MIN)).expr(),
    );
    let update_drag = LinearDragModifier::new(writer.lit(3.0).expr());
    // Length follows speed, as if motion-blurred over a frame or two.
    let length = writer.attr(Attribute::VELOCITY).length() * writer.lit(0.035) + writer.lit(0.05);
    let update_size = SetAttributeModifier::new(Attribute::SIZE2, length.vec2(writer.lit(0.06)).expr());

    let cooling = Gradient::new()
        .with_key(0.0, Vec4::new(24.0, 18.0, 10.0, 1.0))
        .with_key(0.25, Vec4::new(10.0, 4.0, 1.0, 1.0))
        .with_key(0.65, Vec4::new(3.0, 0.6, 0.1, 1.0))
        .with_key(1.0, Vec4::new(0.0, 0.0, 0.0, 0.0));

    EffectAsset::new(256, SpawnerSettings::once(SPARK_PARTICLES.into()), writer.finish())
        .with_name("explosion sparks")
        .with_alpha_mode(bevy_hanabi::AlphaMode::Add)
        .init(init_position)
        .init(init_velocity)
        .init(init_age)
        .init(init_lifetime)
        .update(update_drag)
        .update(update_size)
        .render(ColorOverLifetimeModifier::new(cooling))
        .render(OrientModifier::new(OrientMode::AlongVelocity))
}

/// A `PUFF_GRID` × `PUFF_GRID` atlas of soft, ragged puffs, each a radial falloff eaten into
/// by fractal noise. Premultiplied white: the particle colour tints it.
fn puff_atlas() -> Image {
    let size = PUFF_GRID * PUFF_TEXELS;
    let mut data = vec![0u8; (size * size * 4) as usize];
    for sprite in 0..PUFF_GRID * PUFF_GRID {
        let noise = Fbm::<Perlin>::new(sprite).set_octaves(5).set_frequency(3.0);
        let origin = UVec2::new(sprite % PUFF_GRID, sprite / PUFF_GRID) * PUFF_TEXELS;
        for y in 0..PUFF_TEXELS {
            for x in 0..PUFF_TEXELS {
                // -1..1 across the sprite.
                let uv = (Vec2::new(x as f32, y as f32) + 0.5) / PUFF_TEXELS as f32 * 2.0 - 1.0;
                let distance = uv.length();
                let falloff = (1.0 - distance * distance).max(0.0);
                let detail = noise.get([uv.x as f64, uv.y as f64]) as f32;
                let density = smoothstep(0.05, 0.75, falloff + 0.45 * detail - 0.1) * (1.0 - smoothstep(0.8, 1.0, distance));
                // Darker crevices give the puff some body.
                let shade = density * (0.75 + 0.25 * detail.clamp(-1.0, 1.0));
                let texel = origin + UVec2::new(x, y);
                let index = ((texel.y * size + texel.x) * 4) as usize;
                let to_byte = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
                data[index..index + 4].copy_from_slice(&[to_byte(shade), to_byte(shade), to_byte(shade), to_byte(density)]);
            }
        }
    }
    Image::new(
        Extent3d { width: size, height: size, depth_or_array_layers: 1 },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    )
}

fn smoothstep(edge0: f32, edge1: f32, value: f32) -> f32 {
    let t = ((value - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn fade_meshes(
    time: Res<Time>,
    mut explosions: Query<(Entity, &mut Fading, &mut Transform)>,
    mut materials: ResMut<Assets<GlowMaterial>>,
    mut commands: Commands,
) {
    for (entity, mut fading, mut transform) in &mut explosions {
        fading.age += time.delta_secs();
        let progress = fading.age / fading.duration;
        if progress >= 1.0 {
            commands.entity(entity).despawn();
            continue;
        }
        let brightness = match fading.kind {
            FadingKind::Flash { radius } => {
                // Expands quickly, then hangs while it fades.
                let growth = 1.0 - (1.0 - progress).powi(3);
                transform.scale = Vec3::splat(radius * (0.3 + 0.7 * growth));
                (1.0 - progress).powi(2)
            }
            FadingKind::Shards => 1.0 - progress,
            FadingKind::Dust { radius } => {
                // Billows out and thins.
                let growth = 1.0 - (1.0 - progress).powi(2);
                transform.scale = Vec3::splat(radius * (0.4 + 0.6 * growth));
                1.0 - progress
            }
            FadingKind::Streak { length } => {
                // Shoots out at once and narrows to a line.
                let growth = 1.0 - (1.0 - progress).powi(4);
                transform.scale = Vec3::new(WARP_STREAK_WIDTH * (1.0 - progress), length * growth, 1.0);
                1.0 - progress
            }
        };
        if let Some(mut material) = materials.get_mut(&fading.material) {
            material.set_unlit_color(fading.color * brightness);
            material.set_star_color(fading.lit_color * brightness);
            material.set_light_source_color(fading.lit_color * brightness);
        }
    }
}

fn move_shards(time: Res<Time>, mut shards: Query<(&mut Shard, &mut Transform)>) {
    let delta = time.delta_secs();
    for (mut shard, mut transform) in &mut shards {
        transform.translation += (shard.velocity * delta).extend(0.0);
        transform.rotate_z(shard.spin * delta);
        shard.velocity *= (-2.0 * delta).exp();
    }
}

/// The outline (in source space) and cuts of an asteroid when last seen, to tell which
/// cuts are new: each new cut is a chip that came off.
#[derive(Component)]
struct ChipWatch {
    outline: Vec<Vec2>,
    cuts: Vec<Cut>,
}

impl ChipWatch {
    fn of(shape: &AsteroidShape) -> Self {
        Self {
            outline: shape.vertices.iter().map(|&v| v + shape.source_offset).collect(),
            cuts: shape.cuts.clone(),
        }
    }
}

/// A puff of dust and a few bits of rock where a chip came off an asteroid, if a local
/// ship has line of sight to the spot. The chip is what the new cut took off the outline
/// as last seen; a chip big enough to fly off as an asteroid gets the puff too.
fn show_chip_dust(
    mut asteroids: Query<(Entity, &AsteroidShape, &Position, &Rotation, Option<&mut ChipWatch>), Changed<AsteroidShape>>,
    sight: LocalSight,
    viewers: Query<&Position, With<LocalShip>>,
    spatial: SpatialQuery,
    occluders: Query<&Occluder>,
    assets: Res<ExplosionAssets>,
    textures: Res<LightFieldTextures>,
    mut materials: ResMut<Assets<GlowMaterial>>,
    mut commands: Commands,
) {
    for (asteroid, shape, position, rotation, watch) in &mut asteroids {
        let Some(mut watch) = watch else {
            commands.entity(asteroid).insert(ChipWatch::of(shape));
            continue;
        };
        for cut in shape.cuts.iter().filter(|cut| !watch.cuts.contains(cut)) {
            let chip = clip_half_plane(&watch.outline, cut.point, -cut.normal);
            if chip.len() < 3 {
                continue;
            }
            let outward = *rotation * -cut.normal;
            let to_world = |source: Vec2| position.0 + *rotation * (source - shape.source_offset);
            let tip = chip.iter().copied().max_by(|a, b| a.dot(-cut.normal).total_cmp(&b.dot(-cut.normal)));
            let at = to_world(tip.unwrap_or(cut.point)).lerp(to_world(polygon_centroid(&chip)), 0.5);
            let seen = sight.sees_all()
                || viewers.iter().any(|viewer| {
                    !blocked_by_occluder(&spatial, &occluders, viewer.0, at + outward * 0.3, asteroid)
                });
            if seen {
                let z = shape.height * 0.5;
                let seed = asteroid.to_bits() as u32 ^ cut.point.x.to_bits();
                spawn_chip_dust(&mut commands, &assets, &textures, &mut materials, at.extend(z), outward, polygon_area(&chip), seed);
            }
        }
        *watch = ChipWatch::of(shape);
    }
}

#[allow(clippy::too_many_arguments)]
fn spawn_chip_dust(
    commands: &mut Commands,
    assets: &ExplosionAssets,
    textures: &LightFieldTextures,
    materials: &mut Assets<GlowMaterial>,
    at: Vec3,
    outward: Vec2,
    area: f32,
    seed: u32,
) {
    let glow = |color: LinearRgba, lit: LinearRgba| GlowMaterial::new(textures, color.into(), lit.into(), lit.into());
    let radius = (area.sqrt() * 1.6).clamp(0.6, 4.0);
    let mut random = xorshift(seed ^ at.x.to_bits() ^ at.y.to_bits().rotate_left(16));

    let dust_material = materials.add(glow(DUST_COLOR, DUST_LIT_COLOR));
    commands.spawn((
        Name::new("Chip dust"),
        Fading { material: dust_material.clone(), color: DUST_COLOR, lit_color: DUST_LIT_COLOR, age: 0.0, duration: DUST_SECS, kind: FadingKind::Dust { radius } },
        Shard { velocity: outward * 1.5, spin: 0.0 },
        Mesh3d(assets.disc.clone()),
        MeshMaterial3d(dust_material),
        Transform::from_translation(at).with_scale(Vec3::splat(radius * 0.4)),
    ));

    let debris_material = materials.add(glow(DEBRIS_COLOR, DEBRIS_LIT_COLOR));
    let count = (area * 8.0).round().clamp(3.0, 10.0) as usize;
    commands
        .spawn((
            Name::new("Chip debris"),
            Fading { material: debris_material.clone(), color: DEBRIS_COLOR, lit_color: DEBRIS_LIT_COLOR, age: 0.0, duration: DEBRIS_SECS, kind: FadingKind::Shards },
            Transform::from_translation(at),
            Visibility::default(),
        ))
        .with_children(|parent| {
            for _ in 0..count {
                let direction = Vec2::from_angle((random() - 0.5) * 2.2).rotate(outward);
                parent.spawn((
                    Shard { velocity: direction * (2.0 + 4.0 * random()), spin: (random() - 0.5) * 16.0 },
                    Mesh3d(assets.shard.clone()),
                    MeshMaterial3d(debris_material.clone()),
                    Transform::from_rotation(Quat::from_rotation_z(random() * std::f32::consts::TAU))
                        .with_scale(Vec3::splat(0.25 + 0.3 * random())),
                ));
            }
        });
}

/// Small deterministic hash for scattering the shards; decoration needs no sim RNG.
fn xorshift(seed: u32) -> impl FnMut() -> f32 {
    let mut state = seed.max(1);
    move || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state as f32 / u32::MAX as f32
    }
}

