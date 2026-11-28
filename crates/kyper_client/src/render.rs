//! Minimal visuals: extruded polygons for ships and asteroids, a starfield far below,
//! a faint dust sheet and dust motes that show the light and the asteroids' shadows, and a faint
//! grid so motion is readable.
//!
//! Lighting traces the simulation's light model (`crate::lighting`), so the shadows drawn
//! are the shadows that hide ships. Ships, canisters, mines, seekers, sentries, grapplers,
//! scavengers and nests the local ship can't see aren't drawn.

use std::f32::consts::FRAC_PI_2;

use bevy::{
    asset::RenderAssetUsages,
    camera::visibility::RenderLayers,
    ecs::system::SystemParam,
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
};
use kyper_sim::{arena::ArenaConfig, prelude::*};

const CRYSTAL_COLOR: Color = Color::srgb(0.4, 1.0, 0.8);
pub const SHIELD_CHARGE_COLOR: Color = Color::srgb(0.45, 0.8, 1.0);
pub const REPAIR_KIT_COLOR: Color = Color::srgb(1.0, 0.6, 0.25);

const BEAM_Z: f32 = 0.4;
/// Height of the reference grid, just below the ships.
const GRID_Z: f32 = -0.3;
/// Height of the dust sheet, just below the grid.
const DUST_Z: f32 = -0.35;
/// Dust motes float in a slab around the plane, for a little parallax.
const DUST_MOTE_Z: std::ops::Range<f32> = -3.0..1.0;
/// Motes per square metre.
const DUST_MOTE_DENSITY: f32 = 0.12;
/// Ship model: hull thickness, and the turret sitting on top of it.
const HULL_HEIGHT: f32 = 0.4;
const TURRET_Z: f32 = 0.3;
/// Arrowhead outline inside the hull collider (`SHIP_HULL`), notched at the back where
/// the engine glows.
const HULL_OUTLINE: [Vec2; 4] = [
    Vec2::new(0.0, 1.0),
    Vec2::new(-0.7, -0.7),
    Vec2::new(0.0, -0.35),
    Vec2::new(0.7, -0.7),
];

use crate::{
    LocalShip, LocalShips,
    camera::PlayerView,
    lighting::{GlowMaterial, LightFieldTextures, LitMaterial, StarShadow},
    thruster::{Thruster, Thrusters},
};

/// Nozzles of the ship model: the main engine in the notch at the back, two retros at
/// the nose, and a front and rear side thruster on each flank for strafing and turning.
const SHIP_THRUSTERS: [Thruster; 7] = [
    Thruster { position: Vec2::new(0.0, -0.55), exhaust: Vec2::NEG_Y, size: 1.0 },
    Thruster { position: Vec2::new(-0.12, 0.6), exhaust: Vec2::Y, size: 0.35 },
    Thruster { position: Vec2::new(0.12, 0.6), exhaust: Vec2::Y, size: 0.35 },
    Thruster { position: Vec2::new(-0.26, 0.35), exhaust: Vec2::NEG_X, size: 0.3 },
    Thruster { position: Vec2::new(0.26, 0.35), exhaust: Vec2::X, size: 0.3 },
    Thruster { position: Vec2::new(-0.6, -0.58), exhaust: Vec2::NEG_X, size: 0.3 },
    Thruster { position: Vec2::new(0.6, -0.58), exhaust: Vec2::X, size: 0.3 },
];
use crate::asteroid_mesh::{self, CarvedRock};

pub fn plugin(app: &mut App) {
    app.insert_resource(ClearColor(Color::srgb(0.0, 0.0, 0.0)))
        .init_resource::<RevealAll>()
        .init_resource::<SolidMaterials>()
        .init_gizmo_group::<PointerGizmos<0>>()
        .init_gizmo_group::<PointerGizmos<1>>()
        .add_observer(add_asteroid_visuals)
        .add_observer(add_projectile_visuals)
        .add_observer(add_pickup_visuals)
        .add_observer(add_canister_visuals)
        .add_observer(add_mine_visuals)
        .add_observer(add_seeker_visuals)
        .add_observer(add_sentry_visuals)
        .add_observer(add_grappler_visuals)
        .add_observer(add_scavenger_visuals)
        .add_observer(add_nest_visuals)
        .add_observer(add_transport_visuals)
        .add_systems(
            Startup,
            (
                spawn_dust,
                spawn_dust_motes,
                spawn_starfield,
                spawn_nebula,
                spawn_grid,
                create_projectile_assets,
                create_pickup_assets,
                configure_pointer_gizmos,
            ),
        )
        .add_systems(
            Update,
            (
                draw_reference,
                add_ship_visuals,
                orient_turrets,
                toggle_reveal_all,
                apply_sight,
                draw_beams,
                draw_crystals,
                draw_canister_fill,
                blink_armed_mines,
                point_seeker_flames,
                aim_sentries,
                fill_nests,
                (show_transports, flash_warp_ins, draw_transports, draw_warp_in_flashes).chain(),
                draw_evac_pointers::<0>,
                draw_evac_pointers::<1>,
            ),
        );
}

/// Shared materials of the solid meshes.
#[derive(Resource)]
struct SolidMaterials {
    asteroid: Handle<LitMaterial>,
    canister: Handle<LitMaterial>,
    mine: Handle<LitMaterial>,
    mine_light: Handle<StandardMaterial>,
    seeker: Handle<LitMaterial>,
    seeker_flame: Handle<StandardMaterial>,
    sentry: Handle<LitMaterial>,
    sentry_head: Handle<LitMaterial>,
    sentry_lens: Handle<StandardMaterial>,
    grappler: Handle<LitMaterial>,
    grappler_lens: Handle<StandardMaterial>,
    scavenger: Handle<LitMaterial>,
    scavenger_lens: Handle<StandardMaterial>,
    nest: Handle<LitMaterial>,
    nest_store: Handle<StandardMaterial>,
    transport: Handle<LitMaterial>,
    local_ship: ShipMaterials,
    other_ship: ShipMaterials,
}

const LOCAL_SHIP_COLOR: Color = Color::srgb(0.3, 0.8, 1.0);
const OTHER_SHIP_COLOR: Color = Color::srgb(1.0, 0.4, 0.3);

struct ShipMaterials {
    color: Color,
    hull: Handle<LitMaterial>,
    turret: Handle<LitMaterial>,
    engine: Handle<StandardMaterial>,
}

impl FromWorld for SolidMaterials {
    fn from_world(world: &mut World) -> Self {
        let textures = world.resource::<LightFieldTextures>().clone();
        let lit = |world: &mut World, color: Color, emissive: LinearRgba, star_shadow: StarShadow| {
            world
                .resource_mut::<Assets<LitMaterial>>()
                .add(LitMaterial::new(&textures, color, emissive, star_shadow))
        };
        let ship = |world: &mut World, color: Color| {
            let turret_color = color.mix(&Color::WHITE, 0.45);
            ShipMaterials {
                color,
                hull: lit(world, color, color.to_linear() * 0.3, StarShadow::Plane),
                turret: lit(world, turret_color, turret_color.to_linear() * 0.3, StarShadow::Plane),
                engine: world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial {
                    base_color: Color::WHITE,
                    emissive: color.mix(&Color::WHITE, 0.3).to_linear() * 12.0,
                    ..default()
                }),
            }
        };
        Self {
            asteroid: lit(world, asteroid_mesh::SURFACE_COLOR, LinearRgba::BLACK, StarShadow::SurfaceHeight),
            canister: lit(world, Color::srgb(0.75, 0.7, 0.3), LinearRgba::BLACK, StarShadow::Plane),
            mine: lit(world, Color::srgb(0.35, 0.33, 0.32), LinearRgba::BLACK, StarShadow::Plane),
            mine_light: world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial {
                base_color: Color::WHITE,
                emissive: LinearRgba::rgb(14.0, 1.5, 0.6),
                unlit: true,
                ..default()
            }),
            seeker: lit(world, Color::srgb(0.45, 0.2, 0.18), LinearRgba::rgb(0.08, 0.0, 0.0), StarShadow::Plane),
            seeker_flame: world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial {
                base_color: Color::WHITE,
                emissive: LinearRgba::rgb(10.0, 3.0, 0.4),
                unlit: true,
                ..default()
            }),
            sentry: lit(world, Color::srgb(0.32, 0.3, 0.34), LinearRgba::BLACK, StarShadow::Plane),
            sentry_head: lit(world, Color::srgb(0.6, 0.3, 0.26), LinearRgba::rgb(0.06, 0.01, 0.0), StarShadow::Plane),
            sentry_lens: world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial {
                base_color: Color::WHITE,
                emissive: LinearRgba::rgb(12.0, 11.0, 8.0),
                unlit: true,
                ..default()
            }),
            grappler: lit(world, Color::srgb(0.3, 0.36, 0.3), LinearRgba::BLACK, StarShadow::Plane),
            grappler_lens: world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial {
                base_color: Color::WHITE,
                emissive: LinearRgba::rgb(2.0, 7.0, 9.0),
                unlit: true,
                ..default()
            }),
            scavenger: lit(world, Color::srgb(0.5, 0.4, 0.22), LinearRgba::BLACK, StarShadow::Plane),
            scavenger_lens: world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial {
                base_color: Color::WHITE,
                emissive: LinearRgba::rgb(9.0, 5.0, 0.8),
                unlit: true,
                ..default()
            }),
            nest: lit(world, Color::srgb(0.36, 0.3, 0.24), LinearRgba::BLACK, StarShadow::Plane),
            nest_store: world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial {
                base_color: CRYSTAL_COLOR,
                emissive: LinearRgba::rgb(0.6, 2.0, 1.4),
                ..default()
            }),
            transport: lit(world, Color::srgb(0.55, 0.58, 0.62), LinearRgba::BLACK, StarShadow::Plane),
            local_ship: ship(world, LOCAL_SHIP_COLOR),
            other_ship: ship(world, OTHER_SHIP_COLOR),
        }
    }
}

/// Faint, additive dust sheet just below the plane. Lit space glows softly, the
/// asteroids' shadows (and the darkness outside light sources) stay black, and the stars
/// shine through.
fn spawn_dust(
    mut commands: Commands,
    arena: Res<ArenaConfig>,
    textures: Res<LightFieldTextures>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<GlowMaterial>>,
) {
    commands.spawn((
        Name::new("Dust"),
        Mesh3d(meshes.add(Circle::new(arena.radius + 60.0).mesh().resolution(128))),
        MeshMaterial3d(materials.add(GlowMaterial::new(
            &textures,
            Color::BLACK,
            Color::srgb(0.06, 0.068, 0.095),
            Color::srgb(0.05, 0.055, 0.065),
        ))),
        Transform::from_xyz(0.0, 0.0, DUST_Z),
    ));
}

/// Small deterministic random numbers in `0..1` for decoration, which needs no seeded
/// sim RNG.
fn decoration_random(seed: u32) -> impl FnMut() -> f32 {
    let mut state = seed;
    move || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state as f32 / u32::MAX as f32
    }
}

/// Tiny dust motes scattered over the arena. Dark on their own, they catch the star and
/// ship lights, so headlight beams and shadows read as volumes. One static mesh of small
/// quads; the light texture is sampled per mote by world XY.
fn spawn_dust_motes(
    mut commands: Commands,
    arena: Res<ArenaConfig>,
    textures: Res<LightFieldTextures>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<GlowMaterial>>,
) {
    let radius = arena.radius + 60.0;
    let count = (std::f32::consts::PI * radius * radius * DUST_MOTE_DENSITY) as usize;
    let mut random = decoration_random(0x51f1_5eed);
    let mut positions: Vec<[f32; 3]> = Vec::with_capacity(count * 4);
    let mut indices: Vec<u32> = Vec::with_capacity(count * 6);
    for _ in 0..count {
        // Uniform over the disc.
        let center = Vec2::from_angle(random() * std::f32::consts::TAU) * radius * random().sqrt();
        let z = DUST_MOTE_Z.start + random() * (DUST_MOTE_Z.end - DUST_MOTE_Z.start);
        // Mostly specks, a few larger flakes.
        let half = 0.03 + 0.04 * random().powi(3);
        let base = positions.len() as u32;
        positions.extend([[-half, -half], [half, -half], [half, half], [-half, half]].map(|[x, y]| [center.x + x, center.y + y, z]));
        indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    let normals = vec![[0.0, 0.0, 1.0]; positions.len()];
    let mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
        .with_inserted_indices(Indices::U32(indices));
    commands.spawn((
        Name::new("Dust motes"),
        Mesh3d(meshes.add(mesh)),
        MeshMaterial3d(materials.add(GlowMaterial::new(
            &textures,
            Color::BLACK,
            Color::srgb(0.1, 0.095, 0.09),
            Color::srgb(1.2, 1.3, 1.45),
        ))),
        Transform::default(),
    ));
}

const GRID_SPACING: f32 = 10.0;

/// Very faint grid over the arena so motion is readable. An additive mesh, a little
/// brighter where lit; it never occludes the dust or stars. It covers the whole arena, so
/// every view sees it.
fn spawn_grid(
    mut commands: Commands,
    arena: Res<ArenaConfig>,
    textures: Res<LightFieldTextures>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<GlowMaterial>>,
) {
    let cells = ((arena.radius + 60.0) / GRID_SPACING).ceil() as i32 * 2;
    let half = cells as f32 * GRID_SPACING * 0.5;
    let width = 0.06;
    let mut positions: Vec<[f32; 3]> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();
    let mut quad = |min: Vec2, max: Vec2| {
        let base = positions.len() as u32;
        positions.extend([[min.x, min.y, 0.0], [max.x, min.y, 0.0], [max.x, max.y, 0.0], [min.x, max.y, 0.0]]);
        indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    };
    for i in 0..=cells {
        let offset = -half + i as f32 * GRID_SPACING;
        quad(Vec2::new(offset - width, -half), Vec2::new(offset + width, half));
        quad(Vec2::new(-half, offset - width), Vec2::new(half, offset + width));
    }
    let normals = vec![[0.0, 0.0, 1.0]; positions.len()];
    let mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
        .with_inserted_indices(Indices::U32(indices));
    commands.spawn((
        Name::new("Grid"),
        Mesh3d(meshes.add(mesh)),
        MeshMaterial3d(materials.add(GlowMaterial::new(
            &textures,
            Color::srgb(0.012, 0.016, 0.024),
            Color::srgb(0.012, 0.016, 0.024),
            Color::srgb(0.012, 0.016, 0.024),
        ))),
        Transform::from_xyz(0.0, 0.0, GRID_Z),
    ));
}

/// Faint coloured noise far behind everything: a hint of nebula.
fn spawn_nebula(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
    const SIZE: u32 = 256;
    // Two independent fBm fields blend between a few dim colours.
    let deep_blue = Vec3::new(0.05, 0.08, 0.22);
    let violet = Vec3::new(0.18, 0.06, 0.22);
    let teal = Vec3::new(0.03, 0.16, 0.17);
    let mut data = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let p = Vec2::new(x as f32, y as f32) / SIZE as f32 * 4.0;
            let a = fbm(p, 11);
            let b = fbm(p + Vec2::new(5.2, 1.3), 23);
            let color = deep_blue.lerp(violet, b).lerp(teal, (a - 0.5).max(0.0) * 1.5);
            // Mostly dark, with soft brighter clouds.
            let brightness = ((a - 0.3) * 1.8).clamp(0.0, 1.0).powi(2) * 1.6;
            let rgb = color * brightness;
            data.extend([rgb.x, rgb.y, rgb.z].map(|c| (c.clamp(0.0, 1.0) * 255.0) as u8));
            data.push(255);
        }
    }
    let image = Image::new(
        Extent3d { width: SIZE, height: SIZE, depth_or_array_layers: 1 },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    commands.spawn((
        Name::new("Nebula"),
        Mesh3d(meshes.add(Rectangle::new(2400.0, 2400.0))),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color_texture: Some(images.add(image)),
            unlit: true,
            ..default()
        })),
        Transform::from_xyz(0.0, 0.0, -700.0),
    ));
}

/// Fractal value noise in 0..1.
fn fbm(p: Vec2, seed: u32) -> f32 {
    let mut sum = 0.0;
    let mut amplitude = 0.5;
    let mut frequency = 1.0;
    for octave in 0..5 {
        sum += amplitude * value_noise(p * frequency, seed.wrapping_add(octave * 101));
        amplitude *= 0.5;
        frequency *= 2.0;
    }
    sum / 0.97
}

fn value_noise(p: Vec2, seed: u32) -> f32 {
    let hash = |x: i32, y: i32| {
        let mut h = (x as u32).wrapping_mul(0x8da6_b343) ^ (y as u32).wrapping_mul(0xd816_3841) ^ seed.wrapping_mul(0xcb1a_b31f);
        h ^= h >> 13;
        h = h.wrapping_mul(0x5bd1_e995);
        h ^= h >> 15;
        h as f32 / u32::MAX as f32
    };
    let cell = p.floor();
    let t = p - cell;
    let t = t * t * (Vec2::splat(3.0) - 2.0 * t);
    let (x, y) = (cell.x as i32, cell.y as i32);
    let bottom = hash(x, y) + (hash(x + 1, y) - hash(x, y)) * t.x;
    let top = hash(x, y + 1) + (hash(x + 1, y + 1) - hash(x, y + 1)) * t.x;
    bottom + (top - bottom) * t.y
}

/// Distant stars far below the playfield; they parallax gently as the camera moves.
fn spawn_starfield(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let mesh = meshes.add(Sphere::new(1.0).mesh().ico(0).unwrap());
    let shades = [
        Color::srgb(0.75, 0.8, 1.0),
        Color::srgb(1.0, 0.92, 0.8),
        Color::srgb(0.9, 0.9, 0.95),
    ]
    .map(|color| {
        materials.add(StandardMaterial {
            base_color: color,
            unlit: true,
            ..default()
        })
    });
    let mut random = decoration_random(0x9e37_79b9);
    for _ in 0..2500 {
        let depth = 60.0 + random() * 400.0;
        let spread = 250.0 + depth * 0.6;
        let position = Vec3::new(
            (random() - 0.5) * 2.0 * spread,
            (random() - 0.5) * 2.0 * spread,
            -depth,
        );
        // Mostly faint pinpricks, a few brighter ones.
        let size = depth * 0.0005 * (1.0 + 2.5 * random().powi(6));
        commands.spawn((
            Name::new("Star dot"),
            Mesh3d(mesh.clone()),
            MeshMaterial3d(shades[(random() * 3.0) as usize % 3].clone()),
            Transform::from_translation(position).with_scale(Vec3::splat(size)),
            ));
    }
}

/// Debug: draw everything regardless of what the local ship can see (F4).
#[derive(Resource, Default)]
pub struct RevealAll(pub(crate) bool);


/// What the local players see together. Split-screen draws the union of their sights
/// rather than each half by its own player's: on a shared screen, players can glance at
/// the other half anyway.
#[derive(SystemParam)]
pub struct LocalSight<'w, 's> {
    reveal: Res<'w, RevealAll>,
    viewers: Query<'w, 's, (Entity, &'static Sight), With<LocalShip>>,
}

impl LocalSight<'_, '_> {
    /// Whether any local ship sees `entity`: the local ships themselves, anything in their
    /// sight, and everything when revealed or without local ships.
    pub fn sees(&self, entity: Entity) -> bool {
        self.reveal.0
            || self.viewers.is_empty()
            || self.viewers.iter().any(|(ship, sight)| ship == entity || sight.visible.contains(&entity))
    }

    /// Whether the local players see everything anyway (revealed, or none in the match).
    pub fn sees_all(&self) -> bool {
        self.reveal.0 || self.viewers.is_empty()
    }
}

fn toggle_reveal_all(keys: Res<ButtonInput<KeyCode>>, mut reveal: ResMut<RevealAll>) {
    if keys.just_pressed(KeyCode::F4) {
        reveal.0 = !reveal.0;
        info!("reveal all: {}", reveal.0);
    }
}

/// Hide inactive ships, and ships, canisters, mines, seekers, sentries, grapplers,
/// scavengers and nests no local ship can see.
fn apply_sight(
    sight: LocalSight,
    mut observables: Query<(Entity, &mut Visibility, Has<ShipInactive>), With<Observable>>,
) {
    for (entity, mut visibility, inactive) in &mut observables {
        let shown = sight.sees(entity) && !inactive;
        visibility.set_if_neq(if shown {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
    }
}

#[derive(Resource)]
struct ProjectileAssets {
    mesh: Handle<Mesh>,
    material: Handle<StandardMaterial>,
}

fn create_projectile_assets(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    commands.insert_resource(ProjectileAssets {
        // Capsules are aligned with local Y, which is the projectile's direction of travel.
        mesh: meshes.add(Capsule3d::new(0.08, 0.9)),
        material: materials.add(StandardMaterial {
            base_color: Color::srgb(1.0, 0.8, 0.4),
            emissive: LinearRgba::rgb(12.0, 6.0, 1.5),
            unlit: true,
            ..default()
        }),
    });
}

fn add_projectile_visuals(
    add: On<Add<Projectile>>,
    assets: Option<Res<ProjectileAssets>>,
    mut commands: Commands,
) {
    let Some(assets) = assets else { return };
    commands.entity(add.entity).insert((
        Mesh3d(assets.mesh.clone()),
        MeshMaterial3d(assets.material.clone()),
    ));
}

struct PickupLook {
    mesh: Handle<Mesh>,
    material: Handle<StandardMaterial>,
}

/// One look per kind of pickup: crystal chunks are gems, shield charges small glowing
/// blue cells, repair kits small orange boxes.
#[derive(Resource)]
struct PickupAssets {
    crystal: PickupLook,
    shield_charge: PickupLook,
    repair_kit: PickupLook,
}

fn create_pickup_assets(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    config: Res<PickupConfig>,
) {
    let radius = config.radius;
    let mut glowing = |base_color: Color, emissive: LinearRgba| {
        materials.add(StandardMaterial { base_color, emissive, ..default() })
    };
    commands.insert_resource(PickupAssets {
        crystal: PickupLook {
            mesh: meshes.add(Sphere::new(radius).mesh().ico(1).unwrap()),
            material: glowing(CRYSTAL_COLOR, LinearRgba::rgb(1.5, 5.0, 3.5)),
        },
        shield_charge: PickupLook {
            // Axis along Z, so the cell reads as a disc from above.
            mesh: meshes.add(
                Cylinder::new(radius, radius * 0.8)
                    .mesh()
                    .resolution(8)
                    .build()
                    .rotated_by(Quat::from_rotation_x(FRAC_PI_2)),
            ),
            material: glowing(SHIELD_CHARGE_COLOR, LinearRgba::rgb(1.0, 2.6, 4.0)),
        },
        repair_kit: PickupLook {
            mesh: meshes.add(Cuboid::from_length(radius * 1.5)),
            material: glowing(REPAIR_KIT_COLOR, LinearRgba::rgb(4.0, 1.6, 0.4)),
        },
    });
}

fn add_pickup_visuals(
    add: On<Add<Pickup>>,
    assets: Option<Res<PickupAssets>>,
    pickups: Query<&Pickup>,
    mut commands: Commands,
) {
    let (Some(assets), Ok(pickup)) = (assets, pickups.get(add.entity)) else { return };
    let look = match pickup {
        Pickup::Crystals { .. } => &assets.crystal,
        Pickup::Item(ItemKind::ShieldCharge) => &assets.shield_charge,
        Pickup::Item(ItemKind::RepairKit) => &assets.repair_kit,
    };
    commands
        .entity(add.entity)
        .insert((Mesh3d(look.mesh.clone()), MeshMaterial3d(look.material.clone())));
}

fn add_canister_visuals(
    add: On<Add<Canister>>,
    config: Res<CanisterConfig>,
    materials: Res<SolidMaterials>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let size = config.half_size * 2.0;
    commands.entity(add.entity).insert((
        Mesh3d(meshes.add(Cuboid::new(size.x, size.y, 0.8))),
        MeshMaterial3d(materials.canister.clone()),
    ));
}

/// The warning light on top of a mine, lit while it is armed.
#[derive(Component)]
struct MineLight;

/// A faceted ball with a warning light on top. Both stay hidden with the mine itself, so
/// the light never gives away a mine the local player can't see.
fn add_mine_visuals(
    add: On<Add<Mine>>,
    config: Res<MineConfig>,
    materials: Res<SolidMaterials>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let body = meshes.add(Sphere::new(config.radius).mesh().ico(1).unwrap());
    let light = meshes.add(Sphere::new(config.radius * 0.45).mesh().ico(1).unwrap());
    commands.entity(add.entity).insert((Mesh3d(body), MeshMaterial3d(materials.mine.clone()))).with_child((
        MineLight,
        Mesh3d(light),
        MeshMaterial3d(materials.mine_light.clone()),
        Transform::from_xyz(0.0, 0.0, config.radius * 0.8),
        Visibility::Hidden,
    ));
}

/// Armed mines blink, faster as they are about to go off.
fn blink_armed_mines(
    tick: Res<SimTick>,
    mines: Query<(&Mine, &Children)>,
    mut lights: Query<&mut Visibility, With<MineLight>>,
) {
    for (mine, children) in &mines {
        let on = match *mine {
            Mine::Idle => false,
            Mine::Armed { detonate_tick } => {
                let period = if detonate_tick.saturating_sub(tick.0) < 16 { 4 } else { 8 };
                tick.0 % period < period / 2
            }
        };
        for &child in children {
            if let Ok(mut visibility) = lights.get_mut(child) {
                visibility.set_if_neq(if on { Visibility::Inherited } else { Visibility::Hidden });
            }
        }
    }
}

/// A coarse greenish ball inside a claw ring, with a beam emitter glowing on top. All of
/// it stays hidden with the grappler itself; its beam is drawn like a ship's.
fn add_grappler_visuals(
    add: On<Add<Grappler>>,
    config: Res<GrapplerConfig>,
    materials: Res<SolidMaterials>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let body = meshes.add(Sphere::new(config.radius * 0.8).mesh().ico(0).unwrap());
    let ring = meshes.add(Torus::new(config.radius * 0.8, config.radius));
    let lens = meshes.add(Sphere::new(config.radius * 0.3).mesh().ico(1).unwrap());
    commands.entity(add.entity).insert((Mesh3d(body), MeshMaterial3d(materials.grappler.clone()))).with_children(|parent| {
        // The torus lies in its XZ plane; turn it into the sim's XY plane.
        parent.spawn((
            Mesh3d(ring),
            MeshMaterial3d(materials.grappler.clone()),
            Transform::from_rotation(Quat::from_rotation_x(FRAC_PI_2)),
        ));
        parent.spawn((
            Mesh3d(lens),
            MeshMaterial3d(materials.grappler_lens.clone()),
            Transform::from_xyz(0.0, 0.0, config.radius * 0.7),
        ));
    });
}

/// A squat amber tug with two towing prongs and a glowing beam emitter in front. All of it
/// stays hidden with the scavenger itself; its beam is drawn like a ship's.
fn add_scavenger_visuals(
    add: On<Add<Scavenger>>,
    config: Res<ScavengerConfig>,
    materials: Res<SolidMaterials>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let radius = config.radius;
    let body = meshes.add(Cuboid::new(radius * 1.6, radius * 1.3, radius));
    let prong = meshes.add(Cuboid::new(radius * 0.25, radius * 0.8, radius * 0.5));
    let lens = meshes.add(Sphere::new(radius * 0.25).mesh().ico(1).unwrap());
    commands.entity(add.entity).insert((Mesh3d(body), MeshMaterial3d(materials.scavenger.clone()))).with_children(|parent| {
        for side in [-1.0, 1.0] {
            parent.spawn((
                Mesh3d(prong.clone()),
                MeshMaterial3d(materials.scavenger.clone()),
                Transform::from_xyz(side * radius * 0.6, radius * 0.9, 0.0),
            ));
        }
        parent.spawn((
            Mesh3d(lens),
            MeshMaterial3d(materials.scavenger_lens.clone()),
            Transform::from_xyz(0.0, radius * 0.5, radius * 0.5),
        ));
    });
}

/// The store inside a nest, scaled by how much it holds.
#[derive(Component)]
struct NestStore;

/// Crystals at which a nest's store looks full.
const NEST_FULL_UNITS: f32 = 60.0;

/// A low hexagonal hive with the crystals it hoards glowing in an opening on top. The
/// store stays hidden with the nest itself.
fn add_nest_visuals(
    add: On<Add<Nest>>,
    config: Res<ScavengerConfig>,
    materials: Res<SolidMaterials>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let radius = config.nest_radius;
    // The cylinder's axis is its Y; stand it up along Z.
    let hive = meshes.add(
        Cylinder::new(radius, radius * 0.6).mesh().resolution(6).build().rotated_by(Quat::from_rotation_x(FRAC_PI_2)),
    );
    let store = meshes.add(Sphere::new(radius * 0.45).mesh().ico(1).unwrap());
    commands.entity(add.entity).insert((Mesh3d(hive), MeshMaterial3d(materials.nest.clone()))).with_child((
        NestStore,
        Mesh3d(store),
        MeshMaterial3d(materials.nest_store.clone()),
        Transform::from_xyz(0.0, 0.0, radius * 0.3).with_scale(Vec3::ZERO),
    ));
}

/// The store grows with the crystals in the nest.
fn fill_nests(nests: Query<(&Nest, &Children), Changed<Nest>>, mut stores: Query<&mut Transform, With<NestStore>>) {
    for (nest, children) in &nests {
        let scale = match nest.units {
            0 => 0.0,
            units => 0.3 + 0.7 * (units as f32 / NEST_FULL_UNITS).min(1.0).sqrt(),
        };
        for &child in children {
            if let Ok(mut transform) = stores.get_mut(child) {
                transform.scale = Vec3::splat(scale);
            }
        }
    }
}

/// The thruster flame of a seeker, shown while it hunts.
#[derive(Component)]
struct SeekerFlame;

/// Length of a seeker's flame, relative to its radius.
const SEEKER_FLAME_LENGTH: f32 = 3.0;

/// A faceted reddish ball with a thruster flame. The flame stays hidden with the seeker
/// itself.
fn add_seeker_visuals(
    add: On<Add<Seeker>>,
    config: Res<SeekerConfig>,
    materials: Res<SolidMaterials>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let body = meshes.add(Sphere::new(config.radius).mesh().ico(1).unwrap());
    let flame = meshes.add(Cone { radius: config.radius * 0.75, height: config.radius * SEEKER_FLAME_LENGTH });
    commands.entity(add.entity).insert((Mesh3d(body), MeshMaterial3d(materials.seeker.clone()))).with_child((
        SeekerFlame,
        Mesh3d(flame),
        MeshMaterial3d(materials.seeker_flame.clone()),
        Transform::default(),
        Visibility::Hidden,
    ));
}

/// While a seeker hunts, its flame points away from the target (where it thrusts) and
/// flickers. The seeker body spins freely, so the flame's local transform undoes the spin.
fn point_seeker_flames(
    time: Res<Time>,
    config: Res<SeekerConfig>,
    seekers: Query<(&Seeker, &Transform, &Children), Without<SeekerFlame>>,
    targets: Query<&Transform, Without<SeekerFlame>>,
    mut flames: Query<(&mut Transform, &mut Visibility), With<SeekerFlame>>,
) {
    for (seeker, transform, children) in &seekers {
        let towards = match *seeker {
            Seeker::Hunting { target, .. } => targets
                .get(target)
                .ok()
                .and_then(|target| (target.translation - transform.translation).truncate().try_normalize()),
            Seeker::Drifting { .. } | Seeker::Spent => None,
        };
        for &child in children {
            let Ok((mut flame, mut visibility)) = flames.get_mut(child) else { continue };
            let Some(towards) = towards else {
                visibility.set_if_neq(Visibility::Hidden);
                continue;
            };
            visibility.set_if_neq(Visibility::Inherited);
            let flicker = 0.85 + 0.15 * (time.elapsed_secs() * 47.0).sin();
            let length = config.radius * SEEKER_FLAME_LENGTH;
            let back = (-towards).extend(0.0);
            let local = Transform {
                // The cone tapers towards +Y, away from the body.
                translation: back * (config.radius + length * 0.5 * flicker),
                rotation: Quat::from_rotation_arc(Vec3::Y, back),
                scale: Vec3::new(1.0, flicker, 1.0),
            };
            *flame = Transform {
                translation: transform.rotation.inverse() * local.translation,
                rotation: transform.rotation.inverse() * local.rotation,
                scale: local.scale,
            };
        }
    }
}

/// The turning head of a sentry: searchlight and gun.
#[derive(Component)]
struct SentryHead;

/// The searchlight's lens, lit while the sentry works.
#[derive(Component)]
struct SentryLens;

/// A squat base on the rock with a head on top that carries the barrel and the
/// searchlight. All of it stays hidden with the sentry itself.
fn add_sentry_visuals(
    add: On<Add<Sentry>>,
    config: Res<SentryConfig>,
    materials: Res<SolidMaterials>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let size = config.half_size * 2.0;
    let base = meshes.add(Cuboid::new(size.x, size.y, 0.6));
    let head = meshes.add(Cuboid::new(0.6, 0.5, 0.35));
    let barrel = meshes.add(Capsule3d::new(0.08, 1.0));
    let lens = meshes.add(Cylinder::new(0.18, 0.1));
    commands.entity(add.entity).insert((Mesh3d(base), MeshMaterial3d(materials.sentry.clone()))).with_child((
        SentryHead,
        Mesh3d(head),
        MeshMaterial3d(materials.sentry_head.clone()),
        Transform::from_xyz(0.0, 0.0, 0.45),
        children![
            // Capsules and cylinders are aligned with local Y, the aim.
            (Mesh3d(barrel), MeshMaterial3d(materials.sentry_head.clone()), Transform::from_xyz(0.14, 0.6, 0.0)),
            (
                SentryLens,
                Mesh3d(lens),
                MeshMaterial3d(materials.sentry_lens.clone()),
                Transform::from_xyz(-0.14, 0.27, 0.0),
            ),
        ],
    ));
}

/// Turn sentry heads to their aim; a dead sentry's lens goes dark.
fn aim_sentries(
    sentries: Query<(&Sentry, &Children)>,
    mut heads: Query<(&mut Transform, &Children), With<SentryHead>>,
    mut lenses: Query<&mut Visibility, With<SentryLens>>,
) {
    for (sentry, children) in &sentries {
        let aim = match *sentry {
            Sentry::Active { aim, .. } => Some(aim),
            Sentry::Dead => None,
        };
        for &child in children {
            let Ok((mut transform, head_children)) = heads.get_mut(child) else { continue };
            if let Some(aim) = aim {
                transform.rotation = Quat::from_rotation_z(aim);
            }
            for &part in head_children {
                if let Ok(mut visibility) = lenses.get_mut(part) {
                    visibility.set_if_neq(if aim.is_some() { Visibility::Inherited } else { Visibility::Hidden });
                }
            }
        }
    }
}

/// Surface crystals as small diamonds that grow with the amount; whole units are brighter.
fn draw_crystals(
    mut gizmos: Gizmos,
    config: Res<CrystalConfig>,
    asteroids: Query<(&CrystalDeposit, &Transform)>,
) {
    for (deposit, transform) in &asteroids {
        for slot in &deposit.slots {
            if slot.amount < 0.05 {
                continue;
            }
            let fill = (slot.amount / config.slot_capacity).clamp(0.0, 1.0);
            let size = 0.2 + 0.5 * fill;
            let outward = slot.local_position.normalize_or(Vec2::Y);
            let side = outward.perp() * size * 0.5;
            let base = slot.local_position;
            let points = [
                base + side,
                base + outward * size,
                base - side,
                base - outward * size * 0.3,
                base + side,
            ]
            .map(|p| {
                transform
                    .transform_point(p.extend(0.0))
                    .truncate()
                    .extend(BEAM_Z)
            });
            let alpha = if slot.amount >= 1.0 { 1.0 } else { 0.35 };
            gizmos.linestrip(points, CRYSTAL_COLOR.with_alpha(alpha));
        }
    }
}

/// Fill bar along a canister's side.
fn draw_canister_fill(
    mut gizmos: Gizmos,
    config: Res<CanisterConfig>,
    canisters: Query<(&Canister, &Transform)>,
) {
    for (canister, transform) in &canisters {
        let fill = (canister.units / config.capacity).clamp(0.0, 1.0);
        let half = config.half_size;
        let bottom = Vec2::new(half.x + 0.15, -half.y);
        let to = |p: Vec2| {
            transform
                .transform_point(p.extend(0.0))
                .truncate()
                .extend(BEAM_Z)
        };
        let top = bottom + Vec2::Y * (half.y * 2.0);
        gizmos.line(to(bottom), to(top), Color::srgba(0.4, 0.4, 0.4, 0.5));
        gizmos.line(to(bottom), to(bottom.lerp(top, fill)), CRYSTAL_COLOR);
        if matches!(canister.state, CanisterState::Extracting { .. }) {
            gizmos.circle(
                Isometry3d::from_translation(to(Vec2::ZERO)),
                0.2,
                CRYSTAL_COLOR.with_alpha(0.6),
            );
        }
    }
}

fn add_transport_visuals(
    add: On<Add<Transport>>,
    config: Res<TransportConfig>,
    materials: Res<SolidMaterials>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let size = config.half_size * 2.0;
    commands.entity(add.entity).insert((
        Mesh3d(meshes.add(Cuboid::new(size.x, size.y, 2.0))),
        MeshMaterial3d(materials.transport.clone()),
    ));
}

const EVAC_OWN: Color = Color::srgb(1.0, 0.55, 0.15);
const EVAC_ENEMY: Color = Color::srgb(1.0, 0.25, 0.25);

/// A transport called by a ship of ours, or by someone else's.
pub(crate) fn evac_color(own: bool) -> Color {
    if own { EVAC_OWN } else { EVAC_ENEMY }
}

/// A transport in hyperspace (warping in, or aborted) isn't drawn.
fn show_transports(mut transports: Query<(&Transport, &mut Visibility), Changed<Transport>>) {
    for (transport, mut visibility) in &mut transports {
        visibility.set_if_neq(if transport.state.is_materialised() {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
    }
}

/// The lane a transport is warping in along, kept to flash it once the transport is there.
#[derive(Component)]
struct PendingWarpIn(Lane);

/// The flash along the lane when a transport warps in.
#[derive(Component)]
struct WarpInFlash {
    lane: Lane,
    started_secs: f32,
}

const WARP_IN_FLASH_SECS: f32 = 0.6;

/// Starts the warp flash when a replicated transport goes from warping to being there.
fn flash_warp_ins(
    mut commands: Commands,
    time: Res<Time>,
    transports: Query<(Entity, &Transport, Option<&PendingWarpIn>), Changed<Transport>>,
) {
    for (entity, transport, pending) in &transports {
        match (transport.state, pending) {
            (TransportState::WarpingIn { lane, .. }, _) => {
                commands.entity(entity).insert(PendingWarpIn(lane));
            }
            (TransportState::Waiting { .. }, Some(PendingWarpIn(lane))) => {
                commands
                    .entity(entity)
                    .remove::<PendingWarpIn>()
                    .insert(WarpInFlash { lane: *lane, started_secs: time.elapsed_secs() });
            }
            (
                TransportState::Aborted { .. }
                | TransportState::Waiting { .. }
                | TransportState::Departing { .. }
                | TransportState::LeavingEmpty { .. },
                _,
            ) => {
                commands.entity(entity).remove::<PendingWarpIn>();
            }
        }
    }
}

/// A bright streak down the lane that narrows onto the transport, and a burst around it.
fn draw_warp_in_flashes(
    mut commands: Commands,
    mut gizmos: Gizmos,
    time: Res<Time>,
    config: Res<TransportConfig>,
    local_ships: Res<LocalShips>,
    flashes: Query<(Entity, &Transport, &WarpInFlash, &Transform)>,
) {
    for (entity, transport, flash, transform) in &flashes {
        let progress = (time.elapsed_secs() - flash.started_secs) / WARP_IN_FLASH_SECS;
        if progress >= 1.0 {
            commands.entity(entity).remove::<WarpInFlash>();
            continue;
        }
        let fade = 1.0 - progress;
        let glow = LinearRgba::from(evac_color(local_ships.0.contains(&transport.caller))) * (1.0 + 8.0 * fade * fade);
        let lane = flash.lane;
        let across = lane.direction().perp() * config.lane_width * 0.5 * fade;
        for offset in [-1.0, -0.5, 0.0, 0.5, 1.0] {
            let side = across * offset;
            gizmos.line((lane.start + side).extend(BEAM_Z), (lane.end + side).extend(BEAM_Z), glow.with_alpha(fade));
        }
        let center = transform.translation.truncate().extend(BEAM_Z);
        gizmos.rect(
            Isometry3d::new(center, transform.rotation),
            config.half_size * 2.0 * (1.0 + progress * 1.5),
            glow.with_alpha(fade),
        );
    }
}

/// Lines across a warping transport's lane are this far apart (m).
const LANE_FILL_SPACING: f32 = 1.0;

/// The lane of a transport warping in, filling up from the edge as the countdown runs, and
/// the beacon pulse at its end; the docking ring while it waits; and a hull bar.
fn draw_transports(
    mut gizmos: Gizmos,
    time: Res<Time>,
    tick: Res<SimTick>,
    config: Res<TransportConfig>,
    local_ships: Res<LocalShips>,
    transports: Query<(&Transport, &Health, &Transform)>,
) {
    for (transport, health, transform) in &transports {
        // Drawn once for all views: any local player's transport counts as ours.
        let color = evac_color(local_ships.0.contains(&transport.caller));
        let center = transform.translation.truncate();
        match transport.state {
            TransportState::WarpingIn { lane, warp_tick } => {
                let lane_isometry = Isometry3d::new(
                    lane.centre().extend(BEAM_Z),
                    Quat::from_rotation_z(lane.rotation().as_radians()),
                );
                gizmos.rect(lane_isometry, Vec2::new(config.lane_width, lane.length()), color.with_alpha(0.7));
                let remaining = warp_tick.saturating_sub(tick.0) as f32 / config.telegraph_ticks.max(1) as f32;
                let filled = lane.length() * (1.0 - remaining).clamp(0.0, 1.0);
                let across = lane.direction().perp() * config.lane_width * 0.5;
                let mut along = 0.0;
                while along <= filled {
                    let point = lane.start + lane.direction() * along;
                    gizmos.line((point - across).extend(BEAM_Z), (point + across).extend(BEAM_Z), color.with_alpha(0.35));
                    along += LANE_FILL_SPACING;
                }
                let beacon = Isometry3d::from_translation(transport.beacon.extend(BEAM_Z));
                gizmos.circle(beacon, 0.6, color);
                for i in 0..3 {
                    let phase = (time.elapsed_secs() * 0.6 + i as f32 / 3.0).fract();
                    gizmos
                        .circle(beacon, 1.0 + phase * (config.half_size.y + config.docking_range), color.with_alpha(0.5 * (1.0 - phase)))
                        .resolution(64);
                }
            }
            TransportState::Waiting { .. } => {
                let pulse = 0.5 + 0.3 * (time.elapsed_secs() * 4.0).sin();
                let range = Vec2::splat(config.docking_range * 2.0);
                gizmos.rect(
                    Isometry3d::new(center.extend(BEAM_Z), transform.rotation),
                    config.half_size * 2.0 + range,
                    color.with_alpha(pulse),
                );
            }
            TransportState::Aborted { .. } | TransportState::Departing { .. } | TransportState::LeavingEmpty { .. } => {}
        }
        if !transport.state.is_materialised() {
            continue;
        }
        // Hull bar, beside the transport.
        let start = center + Vec2::new(-config.half_size.y, config.half_size.y + 1.5);
        let full = Vec2::X * config.half_size.y * 2.0;
        gizmos.line(start.extend(BEAM_Z), (start + full).extend(BEAM_Z), Color::srgba(0.4, 0.4, 0.4, 0.5));
        gizmos.line(start.extend(BEAM_Z), (start + full * health.fraction()).extend(BEAM_Z), color);
    }
}

/// Hairline gizmos for HUD-like marks in the world, like a technical drawing. One group
/// per view, on that view's own render layer, so a mark at one view's edge doesn't show in
/// the other where they overlap.
#[derive(Default, Reflect, GizmoConfigGroup)]
struct PointerGizmos<const VIEW: usize>;

fn configure_pointer_gizmos(mut store: ResMut<GizmoConfigStore>) {
    fn configure<const VIEW: usize>(store: &mut GizmoConfigStore) {
        let config = store.config_mut::<PointerGizmos<VIEW>>().0;
        config.line.width = 1.0;
        config.render_layers = RenderLayers::layer(PlayerView::own_layer(VIEW));
    }
    configure::<0>(&mut store);
    configure::<1>(&mut store);
}

/// Evac pointer size and its distance from the view's edges (logical px). The bottom
/// inset clears the HUD strip, which is taller in a split view.
const POINTER_SHAFT: f32 = 22.0;
/// Each head line runs back this far along and across the shaft: a 90° head.
const POINTER_HEAD_LENGTH: f32 = 9.0;
const POINTER_EDGE_INSET: f32 = 24.0;

/// Arrow at the view's edge towards a transport (ours or someone else's) that is out of
/// view: three hairlines, laid out in screen space and drawn on the play plane.
fn draw_evac_pointers<const VIEW: usize>(
    mut gizmos: Gizmos<PointerGizmos<VIEW>>,
    views: Query<(&PlayerView, &Camera, &GlobalTransform)>,
    active_ships: Query<(), (With<Ship>, Without<ShipInactive>)>,
    transports: Query<(&Transport, &Transform)>,
) {
    let split = views.iter().count() > 1;
    let Some((view, camera, camera_transform)) = views.iter().find(|(view, ..)| view.index == VIEW) else { return };
    if !active_ships.contains(view.ship) {
        return;
    }
    let Some(rect) = camera.logical_viewport_rect() else { return };
    let to_plane = |screen: Vec2| {
        let ray = camera.viewport_to_world(camera_transform, screen).ok()?;
        let distance = (BEAM_Z - ray.origin.z) / ray.direction.z;
        Some(ray.get_point(distance))
    };
    let bottom_inset = crate::hud::HudLayout::for_split(split).pointer_bottom_inset();
    let (min, max) = (rect.min + POINTER_EDGE_INSET, rect.max - Vec2::new(POINTER_EDGE_INSET, bottom_inset));
    let center = rect.center();

    let view_centre = to_plane(center).map(|point| point.truncate());
    for (transport, transform) in &transports {
        let target = match transport.state {
            // The nearest point of the lane, which matters more than the beacon at its end.
            TransportState::WarpingIn { lane, .. } => view_centre.map_or(transport.beacon, |point| lane.closest_point(point)),
            TransportState::Aborted { .. } => continue,
            TransportState::Waiting { .. } | TransportState::Departing { .. } | TransportState::LeavingEmpty { .. } => {
                transform.translation.truncate()
            }
        };
        let Ok(screen) = camera.world_to_viewport(camera_transform, target.extend(BEAM_Z)) else { continue };
        if screen.cmpge(min).all() && screen.cmple(max).all() {
            continue; // in view
        }
        // Where the line from the view's centre to the target leaves the inset rectangle.
        let offset = screen - center;
        let limit = Vec2::select(offset.cmpgt(Vec2::ZERO), max - center, center - min);
        let scale = (limit / offset.abs()).min_element();
        let direction = offset.normalize();
        let tip = center + offset * scale;
        let head_base = tip - direction * POINTER_HEAD_LENGTH;
        let tail = head_base - direction * POINTER_SHAFT;
        let side = direction.perp() * POINTER_HEAD_LENGTH;

        let lines = [[tail, tip], [head_base - side, tip], [head_base + side, tip]];
        let color = evac_color(transport.caller == view.ship);
        for [from, to] in lines {
            if let (Some(from), Some(to)) = (to_plane(from), to_plane(to)) {
                gizmos.line(from, to, color);
            }
        }
    }
}

/// Beams of ships, grapplers and scavengers. They use the interpolated `Transform`s so the line stays
/// glued to the meshes.
fn draw_beams(
    mut gizmos: Gizmos,
    config: Res<BeamConfig>,
    holders: Query<(&TractorBeam, &Transform)>,
    targets: Query<&Transform>,
) {
    for (beam, holder_tf) in &holders {
        let from = holder_tf.translation.truncate();
        match *beam {
            TractorBeam::Searching { direction } => {
                let to = from + direction.normalize_or_zero() * config.range;
                gizmos.line(
                    from.extend(BEAM_Z),
                    to.extend(BEAM_Z),
                    Color::srgba(0.4, 0.9, 1.0, 0.12),
                );
            }
            TractorBeam::Attached {
                target,
                local_anchor,
                tension,
                ..
            } => {
                let Ok(target_tf) = targets.get(target) else {
                    continue;
                };
                let anchor = target_tf
                    .transform_point(local_anchor.extend(0.0))
                    .truncate();
                // Slack: dim cyan. Taut: bright, shifting to hot white-red near the limit.
                let slack = Color::srgba(0.3, 0.8, 1.0, 0.35);
                let taut = Color::srgb(1.0, 0.5, 0.4);
                let color = slack.mix(&taut, tension.clamp(0.0, 1.0));
                gizmos.line(from.extend(BEAM_Z), anchor.extend(BEAM_Z), color);
                gizmos.circle(
                    Isometry3d::from_translation(anchor.extend(BEAM_Z)),
                    0.25,
                    color,
                );
            }
            TractorBeam::Idle | TractorBeam::Broken => {}
        }
    }
}

/// The turret model; turned from the sim's [`Turret`] angle.
#[derive(Component)]
struct TurretModel;

/// A system rather than an `Add<Ship>` observer: the colour depends on `LocalShip`,
/// which is inserted after the ship is spawned.
fn add_ship_visuals(
    ships: Query<(Entity, Has<LocalShip>), (With<Ship>, Without<Mesh3d>)>,
    materials: Res<SolidMaterials>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    for (ship, is_local) in &ships {
        let materials = if is_local { &materials.local_ship } else { &materials.other_ship };
        let barrel_outline = [
            Vec2::new(-0.07, 0.0),
            Vec2::new(0.07, 0.0),
            Vec2::new(0.07, 0.95),
            Vec2::new(-0.07, 0.95),
        ];
        let turret_outline: Vec<Vec2> = (0..8)
            .map(|i| Vec2::from_angle(i as f32 * std::f32::consts::TAU / 8.0) * 0.3)
            .collect();
        let engine_outline = [
            Vec2::new(-0.4, -0.6),
            Vec2::new(0.0, -0.7),
            Vec2::new(0.4, -0.6),
            Vec2::new(0.0, -0.4),
        ];
        commands.entity(ship).insert((
            Mesh3d(meshes.add(extruded_polygon(&HULL_OUTLINE, HULL_HEIGHT))),
            MeshMaterial3d(materials.hull.clone()),
            Thrusters { layout: &SHIP_THRUSTERS, color: materials.color },
            children![
                (
                    Name::new("Engine glow"),
                    Mesh3d(meshes.add(extruded_polygon(&engine_outline, HULL_HEIGHT * 0.6))),
                    MeshMaterial3d(materials.engine.clone()),
                    Transform::default(),
                ),
                (
                    Name::new("Turret"),
                    TurretModel,
                    Mesh3d(meshes.add(extruded_polygon(&turret_outline, 0.2))),
                    MeshMaterial3d(materials.turret.clone()),
                    Transform::from_xyz(0.0, 0.0, TURRET_Z),
                    children![(
                        Name::new("Barrel"),
                        Mesh3d(meshes.add(extruded_polygon(&barrel_outline, 0.12))),
                        MeshMaterial3d(materials.turret.clone()),
                        Transform::default(),
                    )],
                ),
            ],
        ));
    }
}

/// Turn turret models to the sim's world-space turret angle, relative to the hull.
fn orient_turrets(
    ships: Query<(&Turret, &Transform), With<Ship>>,
    mut models: Query<(&ChildOf, &mut Transform), (With<TurretModel>, Without<Ship>)>,
) {
    for (child_of, mut transform) in &mut models {
        let Ok((turret, hull)) = ships.get(child_of.parent()) else {
            continue;
        };
        transform.rotation = hull.rotation.inverse() * Quat::from_rotation_z(turret.angle);
    }
}

/// Builds the mesh of an asteroid, and rebuilds it whenever a chip changes its shape
/// (carving only the new cuts into the rock's [`CarvedRock`]).
fn add_asteroid_visuals(
    insert: On<Insert<AsteroidShape>>,
    shapes: Query<(&AsteroidShape, Option<&CarvedRock>)>,
    materials: Res<SolidMaterials>,
    models: Res<AsteroidModels>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let Ok((shape, previous)) = shapes.get(insert.entity) else {
        return;
    };
    let carved = CarvedRock::new(shape, &models, previous);
    let mesh = carved.as_ref().and_then(|carved| carved.render_mesh(shape, &models)).unwrap_or_else(|| {
        warn!("could not build asteroid mesh from {:?}, using a prism", shape.source);
        extruded_polygon(&shape.vertices, shape.height)
    });
    let mut asteroid = commands.entity(insert.entity);
    asteroid.insert((Mesh3d(meshes.add(mesh)), MeshMaterial3d(materials.asteroid.clone())));
    match carved {
        Some(carved) => asteroid.insert(carved),
        None => asteroid.remove::<CarvedRock>(),
    };
}

fn draw_reference(mut gizmos: Gizmos, arena: Res<ArenaConfig>) {
    gizmos
        .circle(
            Isometry3d::IDENTITY,
            arena.radius,
            Color::srgba(1.0, 0.3, 0.2, 0.6),
        )
        .resolution(256);
}

/// Prism from a convex counter-clockwise polygon, centred on z = 0. Top and sides only
/// (the bottom is never visible from the top-down camera).
pub(crate) fn extruded_polygon(outline: &[Vec2], height: f32) -> Mesh {
    let (top, bottom) = (height * 0.5, -height * 0.5);
    let mut positions: Vec<[f32; 3]> = Vec::new();
    let mut normals: Vec<[f32; 3]> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();

    // Top face: triangle fan.
    for v in outline {
        positions.push([v.x, v.y, top]);
        normals.push([0.0, 0.0, 1.0]);
    }
    for i in 1..outline.len().saturating_sub(1) as u32 {
        indices.extend([0, i, i + 1]);
    }

    // Side walls with flat outward normals.
    for i in 0..outline.len() {
        let a = outline[i];
        let b = outline[(i + 1) % outline.len()];
        let edge = b - a;
        let normal = Vec2::new(edge.y, -edge.x).normalize_or_zero();
        let base = positions.len() as u32;
        for p in [
            [a.x, a.y, bottom],
            [b.x, b.y, bottom],
            [b.x, b.y, top],
            [a.x, a.y, top],
        ] {
            positions.push(p);
            normals.push([normal.x, normal.y, 0.0]);
        }
        indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }

    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
    .with_inserted_indices(Indices::U32(indices))
}
