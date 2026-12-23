//! Explosions where ships are destroyed and where the sim's `Explosion`s (mines, seekers) go off,
//! the dust, sparks and debris where a chip comes off an asteroid, the burst where a transport's
//! cargo container is shot open, and the flash where a transport warps out at the arena edge.
//! Presentation only.
//!
//! Each blast is four parts:
//! - a fireball of GPU particles (`bevy_hanabi`) that starts white hot, cools through orange and
//!   red and turns into dark smoke that drifts and thins out,
//! - sparks: fast, thin streaks stretched along their velocity, cooling as they slow down,
//! - dust that lingers after the smoke: motes and a faint haze, lit like the smoke
//!   (`crate::blast_dust`),
//! - a flash (a `LightPool`), so rocks around the blast light up and cast shadows.
//!
//! A chip throws dust and sparks like a shot hit, only more (`crate::hit`); its debris and
//! warp-outs are simple meshes whose glow material fades out (`Fading`).
//!
//! Triggered by replicated state (`ShipInactive::Destroyed` being added, `Explosion` and
//! `WarpOut` entities, an `AsteroidShape` gaining a cut, a transport `Container` turning
//! `Breached`), not by sim messages, which can be
//! emitted again during a rollback.

use crate::emp::pulse_lightning;
use avian2d::prelude::{Position, Rotation, SpatialQuery, SpatialQueryFilter};
use bevy::{app::Propagate, camera::visibility::RenderLayers, prelude::*};
use bevy_hanabi::{Gradient, prelude::*};
use kyper_sim::geometry::{clip_half_plane, polygon_area, polygon_centroid};
use kyper_sim::light::blocked_by_cross_section;
use kyper_sim::prelude::*;

use crate::GameState;
use crate::blast_dust::{
    BLAST_DUST_LIFETIME_MAX, BlastDustForm, HAZE_DEPTH, MOTE_DEPTH, blast_dust_effect,
};
use crate::camera::PlayerView;
use crate::hit::{HitAssets, ROCK_HIT_Z, spawn_chip_burst};
use crate::lighting::{GlowMaterial, LightPool, MediaFrame, MediaGrid, SceneBuffers};
use crate::render::LocalSight;
use crate::smoke::{
    SMOKE_GRID, SMOKE_TEXTURE_SLOTS, SixWaySmokeModifier, SmokeLightmaps, bake_smoke_lightmaps,
};

/// Above the ships and beams, so the fireball covers the wreck.
const EXPLOSION_Z: f32 = 0.6;
/// Blast radius of a ship explosion. Sim explosions use their own blast radius.
const SHIP_BLAST_RADIUS: f32 = 3.0;

/// Name of the effect property that scales an effect to its blast radius.
const RADIUS_PROPERTY: &str = "radius";
/// Name of the fireball's property holding the unit vector towards the star, which shades
/// its smoke.
const TOWARDS_STAR_PROPERTY: &str = "towards_star";
/// Name of the fireball's property holding where it went off (world xy).
const CENTER_PROPERTY: &str = "center";
/// Name of the effects' property holding which view's media grid covers them.
pub(crate) const LIGHT_VIEW_PROPERTY: &str = "light_view";

const FIRE_PARTICLES: f32 = 110.0;
const FIRE_LIFETIME_MIN: f32 = 1.4;
const FIRE_LIFETIME_MAX: f32 = 3.2;
const SPARK_PARTICLES: f32 = 70.0;
const SPARK_LIFETIME_MIN: f32 = 0.3;
const SPARK_LIFETIME_MAX: f32 = 1.1;

/// The flash lights the world out to this many blast radii.
const FLASH_REACH: f32 = 2.5;
const FLASH_BRIGHTNESS: f32 = 5.0;
const FLASH_SECS: f32 = 0.6;
/// Warm, against the cool white of ship lights.
const FLASH_COLOR: LinearRgba = LinearRgba::rgb(1.75, 0.98, 0.5);

const EMP_PULSE_SECS: f32 = 0.8;
const EMP_PULSE_COLOR: LinearRgba = LinearRgba::rgb(0.8, 4.5, 6.0);
const EMP_FLASH_COLOR: LinearRgba = LinearRgba::rgb(0.35, 1.3, 1.7);

/// Dust glows faintly in the dark and brightly where the star or a light reaches it.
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
            (
                show_sim_explosions,
                show_chip_dust,
                show_warp_outs,
                show_guard_arrivals,
                show_container_breaches,
                fade_flashes,
                expire_effects,
                fade_meshes,
                move_shards,
                follow_light_views,
            ),
        );
}

#[derive(Resource)]
struct ExplosionAssets {
    fire: Handle<EffectAsset>,
    sparks: Handle<EffectAsset>,
    dust_motes: Handle<EffectAsset>,
    dust_haze: Handle<EffectAsset>,
    /// The media grid, which the blast dust reads.
    light: Vec<Handle<Image>>,
    /// What the fireball's smoke is drawn with: its six-way lightmaps and the media grid, in
    /// `SMOKE_TEXTURE_SLOTS` order.
    smoke_textures: Vec<Handle<Image>>,
    /// The warp flash.
    disc: Handle<Mesh>,
    /// The edge of an EMP's pulse.
    ring: Handle<Mesh>,
    /// Chip debris.
    shard: Handle<Mesh>,
    /// The warp streak.
    streak: Handle<Mesh>,
}

impl FromWorld for ExplosionAssets {
    fn from_world(world: &mut World) -> Self {
        let SmokeLightmaps { positive, negative } = bake_smoke_lightmaps();
        let light = vec![world.resource::<MediaGrid>().light.clone()];
        let mut images = world.resource_mut::<Assets<Image>>();
        let smoke_textures = [
            vec![images.add(positive), images.add(negative)],
            light.clone(),
        ]
        .concat();
        let mut effects = world.resource_mut::<Assets<EffectAsset>>();
        let (fire, sparks) = (effects.add(fire_effect()), effects.add(spark_effect()));
        let mut dust = |form| {
            effects.add(blast_dust_effect(
                form,
                RADIUS_PROPERTY,
                LIGHT_VIEW_PROPERTY,
            ))
        };
        let (dust_motes, dust_haze) = (dust(BlastDustForm::Motes), dust(BlastDustForm::Haze));
        let mut meshes = world.resource_mut::<Assets<Mesh>>();
        Self {
            fire,
            sparks,
            dust_motes,
            dust_haze,
            light,
            smoke_textures,
            disc: meshes.add(Circle::new(1.0).mesh().resolution(32)),
            ring: meshes.add(Annulus::new(0.985, 1.0).mesh().resolution(96)),
            shard: meshes.add(Triangle2d::new(
                Vec2::new(0.0, 0.4),
                Vec2::new(-0.1, -0.3),
                Vec2::new(0.1, -0.3),
            )),
            // Unit length from its base, which sits at the origin; tapering to a point.
            streak: meshes.add(Triangle2d::new(
                Vec2::new(-0.5, 0.0),
                Vec2::new(0.5, 0.0),
                Vec2::new(0.0, 1.0),
            )),
        }
    }
}

/// Despawns a finished effect once its longest-lived particle is gone. Gone with the match at
/// the latest.
#[derive(Component)]
#[require(DespawnOnExit<GameState> = DespawnOnExit(GameState::Match))]
pub(crate) struct ExpiresAfter(pub Timer);

/// Fades a flash's `LightPool` out from `peak` over `duration` (s).
#[derive(Component)]
pub(crate) struct FadingFlash {
    pub peak: f32,
    pub age: f32,
    pub duration: f32,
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
    Flash {
        radius: f32,
    },
    Shards,
    /// Shoots out to `length` while it narrows.
    Streak {
        length: f32,
    },
}

/// Marks a `WarpOut` whose effect has been shown.
#[derive(Component)]
struct Shown;

/// The render layers of the views the effect of a sim `Explosion` or `Breakup` has been shown
/// in.
#[derive(Component)]
pub(crate) struct ShownIn(RenderLayers);

impl ShownIn {
    /// The views that see `entity` (`seeing`) but haven't been shown its effect yet, if any,
    /// which from now on count as shown.
    pub(crate) fn show_in_new_views(
        shown_in: Option<Mut<ShownIn>>,
        entity: Entity,
        seeing: RenderLayers,
        commands: &mut Commands,
    ) -> Option<RenderLayers> {
        let unshown = match &shown_in {
            Some(shown_in) => shown_in
                .0
                .iter()
                .fold(seeing, |rest, layer| rest.without(layer)),
            None => seeing,
        };
        if unshown == RenderLayers::none() {
            return None;
        }
        match shown_in {
            Some(mut shown_in) => shown_in.0 = shown_in.0.union(&unshown),
            None => {
                commands.entity(entity).insert(ShownIn(unshown.clone()));
            }
        }
        Some(unshown)
    }
}

/// A shard (or dust cloud) drifting off, slowing down.
#[derive(Component)]
struct Shard {
    velocity: Vec2,
    spin: f32,
}

/// Only in the views whose player could see the ship right before it died: the layers
/// `render::apply_sight` put it on. A glow never reveals a ship (PLAN §7.4).
fn explode_destroyed_ship(
    add: On<Add<ShipInactive>>,
    ships: Query<(&ShipInactive, &Propagate<RenderLayers>)>,
    assets: Res<ExplosionAssets>,
    star: StarDirection,
    mut commands: Commands,
) {
    let Ok((&inactive, Propagate(layers))) = ships.get(add.entity) else {
        return;
    };
    let at = match inactive {
        ShipInactive::Destroyed { at, .. } => at,
        ShipInactive::Aboard | ShipInactive::Extracted { .. } => return,
    };
    if *layers == RenderLayers::none() {
        return;
    }
    let seed = add.entity.to_bits() as u32;
    spawn_explosion(
        &mut commands,
        &assets,
        star.towards(),
        at,
        SHIP_BLAST_RADIUS,
        seed,
        layers.clone(),
    );
}

/// Sim explosions (mines, seekers) in each view once its player sees them: they light
/// themselves up, so that is anyone with line of sight (PLAN §7.3). A blast behind a rock
/// stays unseen.
fn show_sim_explosions(
    mut explosions: Query<(Entity, &Explosion, &Position, Option<&mut ShownIn>)>,
    sight: LocalSight,
    assets: Res<ExplosionAssets>,
    star: StarDirection,
    grid: Res<MediaGrid>,
    scene_buffers: Res<SceneBuffers>,
    mut materials: ResMut<Assets<GlowMaterial>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut commands: Commands,
) {
    for (entity, explosion, position, shown_in) in &mut explosions {
        let seeing = sight.layers_drawing(entity);
        let Some(unshown) = ShownIn::show_in_new_views(shown_in, entity, seeing, &mut commands)
        else {
            continue;
        };
        let seed = entity.to_bits() as u32;
        match explosion.burst {
            Burst::Blast(blast) => spawn_explosion(
                &mut commands,
                &assets,
                star.towards(),
                position.0,
                blast.radius,
                seed,
                unshown,
            ),
            Burst::Emp(pulse) => {
                let material = materials.add(GlowMaterial::new(
                    &grid,
                    &scene_buffers,
                    EMP_PULSE_COLOR.into(),
                    Color::BLACK,
                    Color::BLACK,
                ));
                let lightning = meshes.add(pulse_lightning(seed));
                spawn_emp_pulse(
                    &mut commands,
                    [assets.ring.clone(), lightning],
                    material,
                    position.0,
                    pulse.radius,
                    unshown,
                );
            }
        }
    }
}

/// An EMP: a ring that runs out to the pulse's radius, so it shows whom it reaches, with
/// lightning inside it and a cold flash. No fire, no dust.
fn spawn_emp_pulse(
    commands: &mut Commands,
    meshes: [Handle<Mesh>; 2],
    material: Handle<GlowMaterial>,
    at: Vec2,
    radius: f32,
    layers: RenderLayers,
) {
    let transform = Transform::from_translation(at.extend(EXPLOSION_Z));
    for mesh in meshes {
        commands.spawn((
            Name::new("EMP pulse"),
            Fading {
                material: material.clone(),
                color: EMP_PULSE_COLOR,
                lit_color: LinearRgba::BLACK,
                age: 0.0,
                duration: EMP_PULSE_SECS,
                kind: FadingKind::Flash { radius },
            },
            Mesh3d(mesh),
            MeshMaterial3d(material.clone()),
            transform.with_scale(Vec3::splat(radius * 0.3)),
            layers.clone(),
        ));
    }
    commands.spawn((
        Name::new("EMP flash"),
        LightPool {
            radius: radius * 1.5,
            brightness: FLASH_BRIGHTNESS,
            color: EMP_FLASH_COLOR,
        },
        FadingFlash {
            peak: FLASH_BRIGHTNESS,
            age: 0.0,
            duration: EMP_PULSE_SECS,
        },
        transform,
        layers,
        ExpiresAfter(Timer::from_seconds(EMP_PULSE_SECS, TimerMode::Once)),
    ));
}

fn spawn_explosion(
    commands: &mut Commands,
    assets: &ExplosionAssets,
    towards_star: Vec3,
    at: Vec2,
    blast_radius: f32,
    seed: u32,
    layers: RenderLayers,
) {
    // Every blast gets its own particle randomness, or all of them would look alike.
    let seed = seed ^ at.x.to_bits() ^ at.y.to_bits().rotate_left(16);
    let transform = Transform::from_translation(at.extend(EXPLOSION_Z));
    let properties = || {
        EffectProperties::default()
            .with_properties([(RADIUS_PROPERTY.to_string(), blast_radius.into())])
    };

    commands.spawn((
        Name::new("Explosion fireball"),
        ParticleEffect {
            handle: assets.fire.clone(),
            prng_seed: Some(seed),
        },
        ReadsMediaGrid,
        properties().with_properties([
            (TOWARDS_STAR_PROPERTY.to_string(), towards_star.into()),
            (CENTER_PROPERTY.to_string(), at.into()),
            (LIGHT_VIEW_PROPERTY.to_string(), 0.0.into()),
        ]),
        EffectMaterial {
            images: assets.smoke_textures.clone(),
        },
        transform,
        layers.clone(),
        ExpiresAfter(Timer::from_seconds(FIRE_LIFETIME_MAX, TimerMode::Once)),
    ));
    commands.spawn((
        Name::new("Explosion sparks"),
        ParticleEffect {
            handle: assets.sparks.clone(),
            prng_seed: Some(seed.rotate_left(7)),
        },
        properties(),
        transform,
        layers.clone(),
        ExpiresAfter(Timer::from_seconds(SPARK_LIFETIME_MAX, TimerMode::Once)),
    ));
    for (name, effect, seed, depth) in [
        (
            "Explosion dust motes",
            &assets.dust_motes,
            seed.rotate_left(13),
            MOTE_DEPTH,
        ),
        (
            "Explosion dust haze",
            &assets.dust_haze,
            seed.rotate_left(19),
            HAZE_DEPTH,
        ),
    ] {
        commands.spawn((
            Name::new(name),
            ParticleEffect {
                handle: effect.clone(),
                prng_seed: Some(seed),
            },
            ReadsMediaGrid,
            properties().with_properties([(LIGHT_VIEW_PROPERTY.to_string(), 0.0.into())]),
            EffectMaterial {
                images: assets.light.clone(),
            },
            transform.with_translation(at.extend(EXPLOSION_Z + depth)),
            layers.clone(),
            ExpiresAfter(Timer::from_seconds(
                BLAST_DUST_LIFETIME_MAX,
                TimerMode::Once,
            )),
        ));
    }
    commands.spawn((
        Name::new("Explosion flash"),
        LightPool {
            radius: blast_radius * FLASH_REACH,
            brightness: FLASH_BRIGHTNESS,
            color: FLASH_COLOR,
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

/// A particle effect shaded by the media grid, which needs to know which view's grid to read.
#[derive(Component)]
pub(crate) struct ReadsMediaGrid;

/// Keep each effect reading the media grid filled around it: with split-screen, the one
/// that shows the effect nearest its middle, in every view. Materials instead read the grid of
/// the view drawing them, which they can do per view in their shader. An effect can't,
/// because its view is a property set here once for all views. Picking by the effect is
/// nearly as good: an effect on screen lies in the lit part of that view's grid, so it lies in
/// that of the one showing it nearest its middle too; but it holds the lamps that grid's view
/// draws. Particles far from the effect's origin stay inside it as well
/// (`MediaFrame::lit_workgroups`).
fn follow_light_views(
    frame: Res<MediaFrame>,
    mut effects: Query<(&GlobalTransform, &mut EffectProperties), With<ReadsMediaGrid>>,
) {
    for (transform, mut properties) in &mut effects {
        let view = frame.view_nearest(transform.translation().truncate()) as f32;
        if properties.get_stored(LIGHT_VIEW_PROPERTY) != Some(view.into()) {
            properties.set(LIGHT_VIEW_PROPERTY, view.into());
        }
    }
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
fn fade_flashes(time: Res<Time>, mut flashes: Query<(&mut LightPool, &mut FadingFlash)>) {
    for (mut flash, mut fading) in &mut flashes {
        fading.age += time.delta_secs();
        let remaining = (1.0 - fading.age / fading.duration).max(0.0);
        flash.brightness = fading.peak * remaining.powi(3);
    }
}

fn expire_effects(
    time: Res<Time>,
    mut effects: Query<(Entity, &mut ExpiresAfter)>,
    mut commands: Commands,
) {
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
    grid: Res<MediaGrid>,
    scene_buffers: Res<SceneBuffers>,
    mut materials: ResMut<Assets<GlowMaterial>>,
    mut commands: Commands,
) {
    for (entity, warp, position) in &warps {
        commands.entity(entity).insert(Shown);
        let material = materials.add(GlowMaterial::new(
            &grid,
            &scene_buffers,
            WARP_COLOR.into(),
            Color::BLACK,
            Color::BLACK,
        ));
        let at = position.0.extend(EXPLOSION_Z);
        commands.spawn((
            Name::new("Warp flash"),
            Fading {
                material: material.clone(),
                color: WARP_COLOR,
                lit_color: LinearRgba::BLACK,
                age: 0.0,
                duration: WARP_SECS,
                kind: FadingKind::Flash {
                    radius: WARP_FLASH_RADIUS,
                },
            },
            Mesh3d(assets.disc.clone()),
            MeshMaterial3d(material.clone()),
            Transform::from_translation(at).with_scale(Vec3::splat(WARP_FLASH_RADIUS * 0.3)),
        ));
        let rotation = Quat::from_rotation_z(Vec2::Y.angle_to(*warp.direction));
        commands.spawn((
            Name::new("Warp streak"),
            Fading {
                material: material.clone(),
                color: WARP_COLOR,
                lit_color: LinearRgba::BLACK,
                age: 0.0,
                duration: WARP_SECS,
                kind: FadingKind::Streak {
                    length: WARP_STREAK_LENGTH,
                },
            },
            Mesh3d(assets.streak.clone()),
            MeshMaterial3d(material),
            Transform::from_translation(at)
                .with_rotation(rotation)
                .with_scale(Vec3::new(WARP_STREAK_WIDTH, 0.0, 1.0)),
        ));
    }
}

/// A Guard squad warping in: a cold white flash where each ship comes out, smaller than a
/// transport's, and a short streak on the way in. Everyone sees it, like a warp-out.
fn show_guard_arrivals(
    arrivals: Query<(Entity, &GuardArrival), Without<Shown>>,
    assets: Res<ExplosionAssets>,
    grid: Res<MediaGrid>,
    scene_buffers: Res<SceneBuffers>,
    mut materials: ResMut<Assets<GlowMaterial>>,
    mut commands: Commands,
) {
    let color = crate::guards::GUARD_LIGHT.to_linear() * 6.0;
    for (entity, arrival) in &arrivals {
        commands.entity(entity).insert(Shown);
        let material = materials.add(GlowMaterial::new(
            &grid,
            &scene_buffers,
            color.into(),
            Color::BLACK,
            Color::BLACK,
        ));
        let rotation = Quat::from_rotation_z(Vec2::Y.angle_to(*arrival.inward));
        for ship in &arrival.ships {
            let at = ship.extend(EXPLOSION_Z);
            commands.spawn((
                Name::new("Guard warp flash"),
                Fading {
                    material: material.clone(),
                    color,
                    lit_color: LinearRgba::BLACK,
                    age: 0.0,
                    duration: WARP_SECS,
                    kind: FadingKind::Flash {
                        radius: GUARD_WARP_FLASH_RADIUS,
                    },
                },
                Mesh3d(assets.disc.clone()),
                MeshMaterial3d(material.clone()),
                Transform::from_translation(at)
                    .with_scale(Vec3::splat(GUARD_WARP_FLASH_RADIUS * 0.3)),
            ));
            commands.spawn((
                Name::new("Guard warp streak"),
                Fading {
                    material: material.clone(),
                    color,
                    lit_color: LinearRgba::BLACK,
                    age: 0.0,
                    duration: WARP_SECS,
                    kind: FadingKind::Streak {
                        length: GUARD_WARP_STREAK_LENGTH,
                    },
                },
                Mesh3d(assets.streak.clone()),
                MeshMaterial3d(material.clone()),
                // Behind the ship: the streak it leaves coming out of the warp.
                Transform::from_translation(at)
                    .with_rotation(rotation * Quat::from_rotation_z(std::f32::consts::PI))
                    .with_scale(Vec3::new(WARP_STREAK_WIDTH * 0.4, 0.0, 1.0)),
            ));
        }
    }
}

const GUARD_WARP_FLASH_RADIUS: f32 = 3.5;
const GUARD_WARP_STREAK_LENGTH: f32 = 18.0;

/// Blast radius of the small explosion where a container is shot open.
const BREACH_BLAST_RADIUS: f32 = 1.3;
/// How far the crystal sparks and dust of a breach are thrown, as a chip's `strength`.
const BREACH_BURST_STRENGTH: f32 = 2.5;

/// The containers of a transport shown shot open so far.
#[derive(Component)]
struct ShownBreaches([bool; CONTAINERS]);

impl ShownBreaches {
    fn of(transport: &Transport) -> Self {
        Self(
            transport
                .containers
                .map(|container| matches!(container, Container::Breached)),
        )
    }
}

/// A container shot open: a small explosion on its flank and sparks and dust thrown out of
/// it, as its crystals tumble out. Transports are always visible, so everyone sees it.
/// Containers already open when the client first sees the transport show nothing.
fn show_container_breaches(
    mut transports: Query<
        (
            Entity,
            &Transport,
            &Position,
            &Rotation,
            Option<&mut ShownBreaches>,
        ),
        Changed<Transport>,
    >,
    config: Res<TransportConfig>,
    sight: LocalSight,
    assets: Res<ExplosionAssets>,
    hit_assets: Res<HitAssets>,
    star: StarDirection,
    mut commands: Commands,
) {
    for (entity, transport, position, rotation, shown) in &mut transports {
        let Some(mut shown) = shown else {
            commands.entity(entity).insert(ShownBreaches::of(transport));
            continue;
        };
        let now = ShownBreaches::of(transport);
        for (index, area) in config.containers.iter().enumerate() {
            if !now.0[index] || shown.0[index] {
                continue;
            }
            let outboard_x = if area.center().x < 0.0 {
                area.min.x
            } else {
                area.max.x
            };
            let outward = *rotation * Vec2::new(outboard_x.signum(), 0.0);
            let at = position.0 + *rotation * Vec2::new(outboard_x, area.center().y);
            let seed = entity.to_bits() as u32 ^ (index as u32).rotate_left(11);
            let layers = sight.layers_where(|_| true);
            spawn_explosion(
                &mut commands,
                &assets,
                star.towards(),
                at,
                BREACH_BLAST_RADIUS,
                seed,
                layers.clone(),
            );
            spawn_chip_burst(
                &mut commands,
                &hit_assets,
                at.extend(EXPLOSION_Z),
                outward,
                BREACH_BURST_STRENGTH,
                seed,
                layers,
            );
        }
        *shown = now;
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
        // Most puffs stay near the middle, so the cloud is one mass with ragged edges rather
        // than puffs scattered around.
        speed: (radius.clone() * (writer.lit(0.4) + random() * random() * writer.lit(2.6))).expr(),
    };
    // Some puffs start a little cooler, so the fireball isn't one even colour.
    let init_age = SetAttributeModifier::new(
        Attribute::AGE,
        (random() * random() * writer.lit(0.5)).expr(),
    );
    let init_lifetime = SetAttributeModifier::new(
        Attribute::LIFETIME,
        (writer.lit(FIRE_LIFETIME_MIN)
            + random() * writer.lit(FIRE_LIFETIME_MAX - FIRE_LIFETIME_MIN))
        .expr(),
    );
    // Particle attributes: F32_0 rotation at birth, F32_1 size at birth, F32_2 and F32_5 the
    // blast's centre, F32_3 and F32_4 the star direction, F32_6 the light view, F32_7 the
    // blast radius. Properties don't reach the fragment shader, so the smoke shading's
    // inputs are copied into each particle.
    let init_rotation = SetAttributeModifier::new(
        Attribute::F32_0,
        (random() * writer.lit(std::f32::consts::TAU)).expr(),
    );
    let init_base_size = SetAttributeModifier::new(
        Attribute::F32_1,
        (radius.clone() * (writer.lit(0.22) + random() * writer.lit(0.3))).expr(),
    );
    let init_sprite = SetAttributeModifier::new(
        Attribute::SPRITE_INDEX,
        (random() * writer.lit((SMOKE_GRID * SMOKE_GRID) as f32))
            .floor()
            .cast(ScalarType::Int)
            .expr(),
    );

    // Billows out quickly, then hangs: grows to a bit over twice its size at birth.
    let progress = writer.attr(Attribute::AGE) / writer.attr(Attribute::LIFETIME);
    let update_size = SetAttributeModifier::new(
        Attribute::SIZE,
        (writer.attr(Attribute::F32_1) * (writer.lit(0.9) + progress.sqrt() * writer.lit(1.3)))
            .expr(),
    );
    let update_drag = LinearDragModifier::new(writer.lit(3.5).expr());
    // Spin, derived from the random rotation at birth rather than stored: attributes are
    // all taken.
    let birth_rotation = writer.attr(Attribute::F32_0);
    let spin =
        ((birth_rotation.clone() * writer.lit(7.31)).fract() - writer.lit(0.5)) * writer.lit(1.5);
    let rotation = (birth_rotation + spin * writer.attr(Attribute::AGE)).expr();
    let towards_star = writer.prop(writer.add_property(TOWARDS_STAR_PROPERTY, Vec3::Z.into()));
    let center = writer.prop(writer.add_property(CENTER_PROPERTY, Vec2::ZERO.into()));
    let init_copies = [
        (Attribute::F32_3, towards_star.clone().x()),
        (Attribute::F32_4, towards_star.y()),
        (Attribute::F32_2, center.clone().x()),
        (Attribute::F32_5, center.y()),
        (Attribute::F32_7, radius.clone()),
    ]
    .map(|(attribute, value)| SetAttributeModifier::new(attribute, value.expr()));
    // The star is always above the plane, so its z is what's left of the unit vector.
    let (star_x, star_y) = (writer.attr(Attribute::F32_3), writer.attr(Attribute::F32_4));
    let star_z =
        (writer.lit(1.0) - star_x.clone() * star_x.clone() - star_y.clone() * star_y.clone())
            .max(writer.lit(0.0))
            .sqrt();
    let towards_star = star_x.vec3(star_y, star_z).expr();
    // The light layer can change while the smoke hangs (split-screen views move), so it's
    // copied every frame, into F32_6.
    let light_view = writer.prop(writer.add_property(LIGHT_VIEW_PROPERTY, 0.0.into()));
    let update_light_view = SetAttributeModifier::new(Attribute::F32_6, light_view.expr());
    let shading = SixWaySmokeModifier {
        rotation,
        towards_star,
        light_view: writer.attr(Attribute::F32_6).expr(),
        cloud_center: writer
            .attr(Attribute::F32_2)
            .vec2(writer.attr(Attribute::F32_5))
            .expr(),
        cloud_radius: writer.attr(Attribute::F32_7).expr(),
    };

    // rgb: the fire's glow (HDR, so it blooms); a: how much smoke there is. It starts as all
    // fire, cools through orange and red while turning into smoke, and the smoke thins out.
    let cooling = Gradient::new()
        .with_key(0.0, Vec4::new(6.0, 4.0, 2.2, 0.0))
        .with_key(0.05, Vec4::new(5.0, 2.0, 0.45, 0.0))
        .with_key(0.14, Vec4::new(2.6, 0.6, 0.08, 0.12))
        .with_key(0.26, Vec4::new(0.9, 0.12, 0.02, 0.45))
        .with_key(0.4, Vec4::new(0.12, 0.015, 0.0, 0.6))
        .with_key(0.6, Vec4::new(0.0, 0.0, 0.0, 0.6))
        .with_key(1.0, Vec4::new(0.0, 0.0, 0.0, 0.0));

    let mut module = writer.finish();
    for (name, dimension) in SMOKE_TEXTURE_SLOTS {
        module.add_texture_slot(name, dimension);
    }

    let effect = EffectAsset::new(256, SpawnerSettings::once(FIRE_PARTICLES.into()), module)
        .with_name("explosion fireball")
        .with_alpha_mode(bevy_hanabi::AlphaMode::Premultiply)
        .init(init_position)
        .init(init_velocity)
        .init(init_age)
        .init(init_lifetime)
        .init(init_rotation)
        .init(init_base_size)
        .init(init_sprite);
    let effect = init_copies
        .into_iter()
        .fold(effect, |effect, init| effect.init(init));
    effect
        .update(update_size)
        .update(update_drag)
        .update(update_light_view)
        .render(ColorOverLifetimeModifier::new(cooling))
        .render(shading)
        .render(FlipbookModifier {
            sprite_grid_size: UVec2::splat(SMOKE_GRID),
        })
        .render(OrientModifier::new(OrientMode::ParallelCameraDepthPlane).with_rotation(rotation))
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
        (writer.lit(SPARK_LIFETIME_MIN)
            + random() * writer.lit(SPARK_LIFETIME_MAX - SPARK_LIFETIME_MIN))
        .expr(),
    );
    let update_drag = LinearDragModifier::new(writer.lit(3.0).expr());
    // Length follows speed, as if motion-blurred over a frame or two.
    let length = writer.attr(Attribute::VELOCITY).length() * writer.lit(0.035) + writer.lit(0.05);
    let update_size =
        SetAttributeModifier::new(Attribute::SIZE2, length.vec2(writer.lit(0.06)).expr());

    let cooling = Gradient::new()
        .with_key(0.0, Vec4::new(24.0, 18.0, 10.0, 1.0))
        .with_key(0.25, Vec4::new(10.0, 4.0, 1.0, 1.0))
        .with_key(0.65, Vec4::new(3.0, 0.6, 0.1, 1.0))
        .with_key(1.0, Vec4::new(0.0, 0.0, 0.0, 0.0));

    EffectAsset::new(
        256,
        SpawnerSettings::once(SPARK_PARTICLES.into()),
        writer.finish(),
    )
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
            FadingKind::Streak { length } => {
                // Shoots out at once and narrows to a line.
                let growth = 1.0 - (1.0 - progress).powi(4);
                transform.scale =
                    Vec3::new(WARP_STREAK_WIDTH * (1.0 - progress), length * growth, 1.0);
                1.0 - progress
            }
        };
        if let Some(mut material) = materials.get_mut(&fading.material) {
            material.set_unlit_color(fading.color * brightness);
            material.set_star_color(fading.lit_color * brightness);
            material.set_lamp_color(fading.lit_color * brightness);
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
            outline: shape
                .vertices
                .iter()
                .map(|&v| v + shape.source_offset)
                .collect(),
            cuts: shape.cuts.clone(),
        }
    }
}

/// Dust, sparks and a few bits of rock where a chip came off an asteroid, in the views
/// whose ship has line of sight to the spot. The chip is what the new cut took off the outline
/// as last seen; a chip big enough to fly off as an asteroid gets the puff too.
fn show_chip_dust(
    mut asteroids: Query<
        (
            Entity,
            &AsteroidShape,
            &Position,
            &Rotation,
            Option<&mut ChipWatch>,
        ),
        Changed<AsteroidShape>,
    >,
    sight: LocalSight,
    ships: Query<&Position>,
    spatial: SpatialQuery,
    sections: Query<(), With<CrossSection>>,
    assets: Res<ExplosionAssets>,
    hit_assets: Res<HitAssets>,
    grid: Res<MediaGrid>,
    scene_buffers: Res<SceneBuffers>,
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
            let tip = chip
                .iter()
                .copied()
                .max_by(|a, b| a.dot(-cut.normal).total_cmp(&b.dot(-cut.normal)));
            let at =
                to_world(tip.unwrap_or(cut.point)).lerp(to_world(polygon_centroid(&chip)), 0.5);
            let rock = SpatialQueryFilter::from_excluded_entities([asteroid]);
            let seeing = sight.layers_where(|view: &PlayerView| {
                ships.get(view.ship).is_ok_and(|ship| {
                    !blocked_by_cross_section(
                        &spatial,
                        &sections,
                        ship.0,
                        at + outward * 0.3,
                        &rock,
                    )
                })
            });
            if seeing != RenderLayers::none() {
                let z = ROCK_HIT_Z;
                let seed = asteroid.to_bits() as u32 ^ cut.point.x.to_bits();
                let area = polygon_area(&chip);
                // Bigger chips throw their dust further.
                let strength = (0.8 + area.sqrt() * 0.6).clamp(1.0, 2.5);
                spawn_chip_burst(
                    &mut commands,
                    &hit_assets,
                    at.extend(z),
                    outward,
                    strength,
                    seed,
                    seeing.clone(),
                );
                spawn_chip_debris(
                    &mut commands,
                    &assets,
                    &grid,
                    &scene_buffers,
                    &mut materials,
                    at.extend(z),
                    outward,
                    area,
                    seed,
                    seeing,
                );
            }
        }
        *watch = ChipWatch::of(shape);
    }
}

#[allow(clippy::too_many_arguments)]
fn spawn_chip_debris(
    commands: &mut Commands,
    assets: &ExplosionAssets,
    grid: &MediaGrid,
    scene_buffers: &SceneBuffers,
    materials: &mut Assets<GlowMaterial>,
    at: Vec3,
    outward: Vec2,
    area: f32,
    seed: u32,
    layers: RenderLayers,
) {
    let glow = |color: LinearRgba, lit: LinearRgba| {
        GlowMaterial::new(grid, scene_buffers, color.into(), lit.into(), lit.into())
    };
    let mut random = xorshift(seed ^ at.x.to_bits() ^ at.y.to_bits().rotate_left(16));

    let debris_material = materials.add(glow(DEBRIS_COLOR, DEBRIS_LIT_COLOR));
    let count = (area * 8.0).round().clamp(3.0, 10.0) as usize;
    commands
        .spawn((
            Name::new("Chip debris"),
            Fading {
                material: debris_material.clone(),
                color: DEBRIS_COLOR,
                lit_color: DEBRIS_LIT_COLOR,
                age: 0.0,
                duration: DEBRIS_SECS,
                kind: FadingKind::Shards,
            },
            Transform::from_translation(at),
            Visibility::default(),
            Propagate(layers),
        ))
        .with_children(|parent| {
            for _ in 0..count {
                let direction = Vec2::from_angle((random() - 0.5) * 2.2).rotate(outward);
                parent.spawn((
                    Shard {
                        velocity: direction * (2.0 + 4.0 * random()),
                        spin: (random() - 0.5) * 16.0,
                    },
                    Mesh3d(assets.shard.clone()),
                    MeshMaterial3d(debris_material.clone()),
                    Transform::from_rotation(Quat::from_rotation_z(
                        random() * std::f32::consts::TAU,
                    ))
                    .with_scale(Vec3::splat(0.25 + 0.3 * random())),
                ));
            }
        });
}

/// Small deterministic hash for scattering the shards; decoration needs no sim RNG.
pub(crate) fn xorshift(seed: u32) -> impl FnMut() -> f32 {
    let mut state = seed.max(1);
    move || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state as f32 / u32::MAX as f32
    }
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;

    use super::*;

    /// Split-screen: each view is shown an effect once, whenever its player comes to see it.
    #[test]
    fn each_view_is_shown_an_effect_once() {
        let mut world = World::new();
        let effect = world.spawn_empty().id();
        let mut newly_shown = |seeing: RenderLayers| {
            world
                .run_system_once(
                    move |mut shown: Query<Option<&mut ShownIn>>, mut commands: Commands| {
                        let shown_in = shown.get_mut(effect).unwrap();
                        ShownIn::show_in_new_views(shown_in, effect, seeing.clone(), &mut commands)
                    },
                )
                .unwrap()
        };
        let [first, second] = [0, 1].map(PlayerView::own_layer).map(RenderLayers::layer);
        assert_eq!(newly_shown(RenderLayers::none()), None);
        assert_eq!(newly_shown(first.clone()), Some(first.clone()));
        assert_eq!(newly_shown(first.clone()), None);
        assert_eq!(newly_shown(first.union(&second)), Some(second));
        assert_eq!(newly_shown(first), None);
    }
}
