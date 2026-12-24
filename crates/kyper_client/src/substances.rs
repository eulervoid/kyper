//! What substances look like, in rocks and loose. Each kind has a look of its own that shows
//! without its colour (PLAN §6.2): Brack is a mineral, Halcene a crystal, Morvane a liquid.
//!
//! In a rock they show all over its surface as veins the rock shader draws
//! (`lighting/vein_surface.wesl`), the more the richer it is ([`Richness`]): seams, shards, or
//! liquid in the cracks. They don't glow, so they take a closer look or a ship's light. A loose
//! chunk is a lump of ore, a cluster of shards or a wobbling blob, the bigger the more units it
//! is; the compact kinds are regular and made of the same stuff: a pressed block of Brack, or
//! shards of Halcene in a collar of it.

use std::f32::consts::{PI, TAU};

use bevy::{
    asset::RenderAssetUsages,
    ecs::system::SystemParam,
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
};
use kyper_sim::prelude::*;

use crate::LocalShip;
use crate::asteroid_mesh::SURFACE_COLOR;
use crate::lighting::{
    Finish, LightPool, RockTextures, RockVeins, SceneBuffers, SceneMaterial, SightFog,
    rock_scene_material, scene_material,
};
use crate::prospecting::KnownDeposits;
use crate::render::{substance_color, substance_light};

/// Different lumps and clusters; each loose chunk picks one.
const CHUNK_VARIANTS: usize = 6;
/// Visual radius (m) of a single loose unit. Its collider is every pickup's
/// (`PickupConfig::radius`).
const CHUNK_RADIUS: f32 = 0.22;
/// The same for a compact one, a little bigger so that its shape reads.
const COMPACT_CHUNK_RADIUS: f32 = 0.25;
/// A chunk of several units is this power of their number as big as a single one: a little
/// more than by volume, so that 2 and 6 units can be told apart...
const CHUNK_GROWTH: f32 = 0.4;
/// ...up to this many times as big (about 16 units), or it would dwarf a ship's modules.
const MAX_CHUNK_SCALE: f32 = 3.0;
/// How much a loose chunk shines by itself, against its colour: just enough to be found in a
/// star shadow.
const CHUNK_SHEEN: f32 = 0.15;
/// A single loose unit's light; a bigger chunk's reaches as much further as it is bigger.
const CHUNK_LIGHT: LightPool = LightPool {
    radius: 1.5,
    brightness: 0.1,
    // Overwritten by its kind's.
    color: LinearRgba::BLACK,
};
/// How far (share of its size) a blob of liquid stretches as it wobbles, and how fast (rad/s).
const WOBBLE: f32 = 0.13;
const WOBBLE_SPEED: f32 = 2.1;

pub fn plugin(app: &mut App) {
    app.register_type::<VeinLooks>()
        .init_resource::<VeinLooks>()
        .init_resource::<RockMaterials>()
        .add_systems(Startup, create_substance_assets)
        .add_observer(add_chunk)
        .add_systems(Update, (sync_veins, size_chunks, wobble_blobs).chain());
}

/// How the veins in rocks look (F2). The rock shader draws them (`lighting/vein_surface.wesl`).
#[derive(Resource, Reflect, Debug, Clone, PartialEq)]
#[reflect(Resource)]
pub struct VeinLooks {
    /// Half their width, as a share of the cells of stone between them (about 1.6 m): on
    /// average, where they grow thickest.
    pub width: f32,
    /// How far over the rock they grow (0..1): lower leaves longer stretches of plain stone.
    pub coverage: f32,
    /// The share of the small cells beside a vein that are shards, in a rock with a crystal.
    pub shard_share: f32,
    /// How much they shine by themselves, against their colour, so a star shadow doesn't
    /// swallow them.
    pub sheen: f32,
}

impl Default for VeinLooks {
    fn default() -> Self {
        Self {
            width: 0.03,
            coverage: 0.6,
            shard_share: 0.4,
            sheen: 0.03,
        }
    }
}

/// A part of a chunk: its shape at the size of a single unit, and what it is made of.
type ChunkPart = (Handle<Mesh>, Handle<SceneMaterial>);

#[derive(Resource)]
struct SubstanceAssets {
    brack_lumps: Vec<ChunkPart>,
    halcene_clusters: Vec<ChunkPart>,
    morvane_blob: ChunkPart,
    pressed_block: ChunkPart,
    /// The collar and the shards in it.
    fused: [ChunkPart; 2],
}

impl SubstanceAssets {
    /// What a loose chunk of `kind` is drawn as; `seed` picks one of its shapes.
    fn chunk(&self, kind: SubstanceKind, seed: u64) -> Vec<ChunkPart> {
        match kind {
            SubstanceKind::Brack => vec![pick(&self.brack_lumps, seed)],
            SubstanceKind::Halcene => vec![pick(&self.halcene_clusters, seed)],
            SubstanceKind::Morvane => vec![self.morvane_blob.clone()],
            SubstanceKind::Pressed => vec![self.pressed_block.clone()],
            SubstanceKind::Fused => self.fused.to_vec(),
        }
    }
}

fn pick(chunks: &[ChunkPart], seed: u64) -> ChunkPart {
    let index = (seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 33) as usize % chunks.len();
    chunks[index].clone()
}

fn create_substance_assets(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<SceneMaterial>>,
    scene_buffers: Res<SceneBuffers>,
) {
    // Darker than on the HUD, where they have to read as flat colours: these take the light.
    let mut material = |kind: SubstanceKind, shade: f32, finish: Finish| {
        let color = Color::from(substance_color(kind).to_linear() * shade).with_alpha(1.0);
        let base = finish.apply(StandardMaterial {
            base_color: color,
            emissive: color.to_linear() * CHUNK_SHEEN,
            ..default()
        });
        // Always visible, like the rocks they come from (PLAN §7.3).
        materials.add(scene_material(&scene_buffers, base, SightFog::Unfogged))
    };
    let metal = Finish {
        metallic: 0.6,
        perceptual_roughness: 0.35,
        reflectance: 0.6,
    };
    let crystal = Finish {
        metallic: 0.0,
        perceptual_roughness: 0.15,
        reflectance: 0.6,
    };
    let liquid = Finish {
        metallic: 0.8,
        perceptual_roughness: 0.12,
        reflectance: 0.6,
    };
    let brack = material(SubstanceKind::Brack, 0.75, metal);
    let halcene = material(SubstanceKind::Halcene, 1.0, crystal);
    let morvane = material(SubstanceKind::Morvane, 0.45, liquid);
    let pressed = material(SubstanceKind::Pressed, 0.75, metal);

    let mut random = xorshift(0x9e37_79b9);
    let mut part = |mesh: Mesh, radius: f32, material: &Handle<SceneMaterial>| {
        let mesh = meshes.add(mesh.scaled_by(Vec3::splat(radius)));
        (mesh, material.clone())
    };
    let brack_lumps = (0..CHUNK_VARIANTS)
        .map(|variant| {
            part(
                lump_mesh(5 + variant % 3, &mut random),
                CHUNK_RADIUS,
                &brack,
            )
        })
        .collect();
    let halcene_clusters = (0..CHUNK_VARIANTS)
        .map(|_| part(cluster_mesh(&mut random), CHUNK_RADIUS, &halcene))
        .collect();
    let blob = Sphere::new(1.0).mesh().ico(4).expect("few enough vertices");
    commands.insert_resource(SubstanceAssets {
        brack_lumps,
        halcene_clusters,
        morvane_blob: part(blob, CHUNK_RADIUS * 0.9, &morvane),
        pressed_block: part(pressed_mesh(), COMPACT_CHUNK_RADIUS, &pressed),
        fused: [
            part(collar_mesh(), COMPACT_CHUNK_RADIUS, &brack),
            part(collared_shards_mesh(), COMPACT_CHUNK_RADIUS, &halcene),
        ],
    });
}

/// The look of a loose chunk, a child of its pickup, whose own transform would scale its
/// collider too.
#[derive(Component)]
struct Chunk;

/// A chunk of liquid, which wobbles.
#[derive(Component)]
struct Blob {
    /// So that no two wobble alike.
    phase: f32,
}

fn add_chunk(
    add: On<Add<Pickup>>,
    assets: Option<Res<SubstanceAssets>>,
    pickups: Query<&Pickup>,
    mut commands: Commands,
) {
    let (Some(assets), Ok(pickup)) = (assets, pickups.get(add.entity)) else {
        return;
    };
    match pickup {
        Pickup::Substances { kind, .. } => {
            let seed = add.entity.to_bits();
            let chunk = commands
                .spawn((
                    Name::new("Substance chunk"),
                    Chunk,
                    LightPool {
                        color: substance_light(*kind),
                        ..CHUNK_LIGHT
                    },
                    ChildOf(add.entity),
                ))
                .id();
            for (mesh, material) in assets.chunk(*kind, seed) {
                let part = commands
                    .spawn((Mesh3d(mesh), MeshMaterial3d(material), ChildOf(chunk)))
                    .id();
                match kind {
                    SubstanceKind::Morvane => {
                        let phase = (seed % 97) as f32;
                        commands.entity(part).insert(Blob { phase });
                    }
                    SubstanceKind::Brack
                    | SubstanceKind::Halcene
                    | SubstanceKind::Pressed
                    | SubstanceKind::Fused => {}
                }
            }
            commands
                .entity(add.entity)
                .insert_if_new(Visibility::default());
        }
        // Everything else gets its look in `render`.
        Pickup::Item(_)
        | Pickup::Weapon(_)
        | Pickup::Module(_)
        | Pickup::DamagedPart(_)
        | Pickup::Valuable(_)
        | Pickup::Material(_) => {}
    }
}

/// How many times as big as a single unit the chunk of `units` is.
fn chunk_scale(units: u32) -> f32 {
    (units.max(1) as f32)
        .powf(CHUNK_GROWTH)
        .min(MAX_CHUNK_SCALE)
}

/// Each is drawn as big as it is, and shrinks when a ship takes a part of it.
fn size_chunks(
    pickups: Query<(&Pickup, &Children), Changed<Pickup>>,
    mut chunks: Query<(&mut Transform, &mut LightPool), With<Chunk>>,
) {
    for (pickup, children) in &pickups {
        let scale = chunk_scale(pickup.units());
        for child in children {
            if let Ok((mut transform, mut light)) = chunks.get_mut(*child) {
                transform.scale = Vec3::splat(scale);
                light.radius = CHUNK_LIGHT.radius * scale;
            }
        }
    }
}

/// Liquid adrift pulls itself together and overshoots, along one axis after the other.
fn wobble_blobs(time: Res<Time>, mut blobs: Query<(&Blob, &mut Transform)>) {
    for (blob, mut transform) in &mut blobs {
        let angle = time.elapsed_secs() * WOBBLE_SPEED + blob.phase;
        let along = 1.0 + WOBBLE * angle.sin();
        let across = 1.0 + WOBBLE * (angle * 0.7).cos();
        transform.scale = Vec3::new(along, across, 1.0 / (along * across));
        transform.rotation = Quat::from_rotation_z(angle * 0.15);
    }
}

/// What rocks' surfaces are drawn with, by what runs through them.
#[derive(Resource)]
struct RockMaterials {
    bare: Handle<SceneMaterial>,
    brack: [Handle<SceneMaterial>; Richness::ALL.len()],
    halcene: [Handle<SceneMaterial>; Richness::ALL.len()],
    morvane: [Handle<SceneMaterial>; Richness::ALL.len()],
}

/// How rich a rock looks. In steps, so rocks share their materials.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Richness {
    /// A fragment that keeps no rig busy.
    Trace,
    Poor,
    Fair,
    Rich,
    Motherlode,
}

impl Richness {
    const ALL: [Richness; 5] = [
        Richness::Trace,
        Richness::Poor,
        Richness::Fair,
        Richness::Rich,
        Richness::Motherlode,
    ];

    /// What a rock that keeps `drills_fed` ships' drills busy looks like.
    fn of(drills_fed: f32, substance_config: &SubstanceConfig) -> Self {
        if drills_fed >= substance_config.motherlode_from {
            Richness::Motherlode
        } else if drills_fed >= 1.0 {
            Richness::Rich
        } else if drills_fed >= 0.75 {
            Richness::Fair
        } else if drills_fed >= 0.4 {
            Richness::Poor
        } else {
            Richness::Trace
        }
    }

    /// How much of the veins [`VeinLooks`] describes shows: 1 for a fair rock.
    fn strength(self) -> f32 {
        match self {
            Richness::Trace => 0.5,
            Richness::Poor => 0.7,
            Richness::Fair => 1.0,
            Richness::Rich => 1.45,
            Richness::Motherlode => 2.0,
        }
    }
}

/// Picks the material a rock's surface is drawn with.
#[derive(SystemParam)]
pub struct RockSurfaces<'w> {
    materials: Res<'w, RockMaterials>,
    substance_config: Res<'w, SubstanceConfig>,
    drill_config: Res<'w, DrillConfig>,
}

impl RockSurfaces<'_> {
    /// The material of a rock with `deposit`, if anything runs through it.
    pub fn material(&self, deposit: Option<&SubstanceDeposit>) -> &Handle<SceneMaterial> {
        let Some(deposit) = deposit else {
            return &self.materials.bare;
        };
        let drills_fed = deposit.drills_fed(&self.drill_config);
        let richness = Richness::of(drills_fed, &self.substance_config);
        let by_richness = match deposit.kind {
            DepositKind::Brack => &self.materials.brack,
            DepositKind::Halcene => &self.materials.halcene,
            DepositKind::Morvane => &self.materials.morvane,
        };
        &by_richness[richness as usize]
    }
}

impl FromWorld for RockMaterials {
    fn from_world(world: &mut World) -> Self {
        let scene_buffers = world.resource::<SceneBuffers>().clone();
        let textures = world.resource::<RockTextures>().clone();
        let mut materials = world.resource_mut::<Assets<SceneMaterial>>();
        let mut rock = |veins| {
            let stone = Finish::STONE.apply(StandardMaterial {
                base_color: SURFACE_COLOR,
                ..default()
            });
            materials.add(rock_scene_material(&scene_buffers, stone, &textures, veins))
        };
        let mut veined = |kind: DepositKind| {
            Richness::ALL.map(|richness| {
                rock(RockVeins::Of {
                    kind,
                    richness: richness.strength(),
                })
            })
        };
        Self {
            brack: veined(DepositKind::Brack),
            halcene: veined(DepositKind::Halcene),
            morvane: veined(DepositKind::Morvane),
            bare: rock(RockVeins::None),
        }
    }
}

/// Keeps a rock's look on the deposit the local players know of in it: a rock shot at grows
/// poorer, a hidden vein found by a prospector shows.
fn sync_veins(
    surfaces: RockSurfaces,
    known_deposits: KnownDeposits,
    changed_surveys: Query<(), (With<LocalShip>, Changed<Survey>)>,
    mut rocks: Query<
        (
            Entity,
            Option<Ref<SubstanceDeposit>>,
            &mut MeshMaterial3d<SceneMaterial>,
        ),
        With<Asteroid>,
    >,
) {
    let all_changed = !changed_surveys.is_empty();
    for (rock, showing, mut material) in &mut rocks {
        if !(all_changed || showing.is_some_and(|deposit| deposit.is_changed())) {
            continue;
        }
        let Some(deposit) = known_deposits.in_rock(rock) else {
            continue;
        };
        let wanted = surfaces.material(Some(deposit));
        if material.0 != *wanted {
            material.0 = wanted.clone();
        }
    }
}

/// A lump of ore of radius about 1: an irregular convex polygon with `corners` corners,
/// extruded, its top and bottom faces bevelled inwards.
fn lump_mesh(corners: usize, random: &mut impl FnMut() -> f32) -> Mesh {
    // Irregular but convex enough: jittered angles, radii between 0.75 and 1.
    let outline: Vec<Vec2> = (0..corners)
        .map(|i| {
            let angle = (i as f32 + (random() - 0.5) * 0.6) / corners as f32 * TAU;
            Vec2::from_angle(angle) * (0.75 + 0.25 * random())
        })
        .collect();
    let half_height = 0.5 + 0.15 * random();
    let bevel = 0.5 + 0.15 * random();
    // On its side, so that its facets take the light differently seen from above.
    let tilt = Quat::from_rotation_y(0.5 * random()) * Quat::from_rotation_x(0.3 + 0.3 * random());
    bevelled_mesh(&outline, half_height, bevel).rotated_by(tilt)
}

/// Shards out of one root, pointing all round, of different lengths.
fn cluster_mesh(random: &mut impl FnMut() -> f32) -> Mesh {
    const SHARDS: usize = 6;
    let shards = (0..SHARDS).map(|i| {
        let angle = (i as f32 + (random() - 0.5) * 0.7) / SHARDS as f32 * TAU;
        let rise = 0.15 + 0.5 * random();
        let length = 0.7 + 0.6 * random();
        shard_mesh(length, 0.17 + 0.09 * random())
            .rotated_by(Quat::from_rotation_z(angle) * Quat::from_rotation_y(-rise))
    });
    joined(shards)
}

/// A crystal along +X from the origin: six-sided, with a point at its end.
fn shard_mesh(length: f32, radius: f32) -> Mesh {
    let ring = |x: f32, radius: f32| -> Vec<Vec3> {
        (0..6)
            .map(|corner| {
                let across = Vec2::from_angle(corner as f32 * TAU / 6.0) * radius;
                Vec3::new(x, across.x, across.y)
            })
            .collect()
    };
    let (root, shoulder) = (ring(0.0, radius * 0.7), ring(length * 0.68, radius));
    let tip = Vec3::new(length, 0.0, 0.0);
    let faces = (0..6).flat_map(|i| {
        let next = (i + 1) % 6;
        [
            vec![root[i], root[next], shoulder[next], shoulder[i]],
            vec![shoulder[i], shoulder[next], tip],
        ]
    });
    flat_shaded_mesh(faces)
}

/// A pressed block: a square with narrow bevels, tilted so that it shows as one from above.
fn pressed_mesh() -> Mesh {
    let outline: Vec<Vec2> = (0..4)
        .map(|corner| Vec2::from_angle((corner as f32 + 0.5) * TAU / 4.0))
        .collect();
    let tilt = Quat::from_rotation_y(0.35) * Quat::from_rotation_x(0.35);
    bevelled_mesh(&outline, 0.5, 0.85).rotated_by(tilt)
}

/// A low hexagonal block, which the shards stand in.
fn collar_mesh() -> Mesh {
    let outline: Vec<Vec2> = (0..6)
        .map(|corner| Vec2::from_angle(corner as f32 * TAU / 6.0))
        .collect();
    bevelled_mesh(&outline, 0.3, 0.8)
}

/// Three shards lying across the collar, their points out past its rim on both sides.
fn collared_shards_mesh() -> Mesh {
    joined((0..6).map(|i| {
        shard_mesh(1.15, 0.2)
            .rotated_by(Quat::from_rotation_z((i as f32 + 0.5) * PI / 3.0))
            .translated_by(Vec3::Z * 0.2)
    }))
}

fn joined(meshes: impl IntoIterator<Item = Mesh>) -> Mesh {
    let mut meshes = meshes.into_iter();
    let mut whole = meshes.next().expect("something to join");
    for mesh in meshes {
        whole.merge(&mesh).expect("they have the same attributes");
    }
    whole
}

/// `outline` (anticlockwise), `2 * half_height` thick, its top and bottom faces shrunk to `bevel`
/// of it. Flat shaded.
fn bevelled_mesh(outline: &[Vec2], half_height: f32, bevel: f32) -> Mesh {
    let corners = outline.len();
    let ring = |z: f32, scale: f32| -> Vec<Vec3> {
        outline.iter().map(|p| (*p * scale).extend(z)).collect()
    };
    let middle = ring(0.0, 1.0);
    let top = ring(half_height, bevel);
    let bottom = ring(-half_height, bevel);

    let sides = (0..corners).flat_map(|i| {
        let next = (i + 1) % corners;
        [
            vec![middle[i], middle[next], top[next], top[i]],
            vec![bottom[i], bottom[next], middle[next], middle[i]],
        ]
    });
    let caps = [top.clone(), bottom.iter().rev().copied().collect()];
    flat_shaded_mesh(sides.chain(caps))
}

/// Convex faces, their corners anticlockwise from outside, each with a normal of its own.
fn flat_shaded_mesh(faces: impl IntoIterator<Item = Vec<Vec3>>) -> Mesh {
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    for corners in faces {
        let normal = (corners[1] - corners[0])
            .cross(corners[2] - corners[0])
            .normalize_or(Vec3::Z);
        for i in 1..corners.len() - 1 {
            for corner in [corners[0], corners[i], corners[i + 1]] {
                positions.push(corner.to_array());
                normals.push(normal.to_array());
            }
        }
    }
    let vertex_count = positions.len() as u32;
    // Kept in the main world too: some are joined before they are drawn.
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
    .with_inserted_indices(Indices::U32((0..vertex_count).collect()))
}

/// Small deterministic random numbers in `0..1` for decoration, which needs no sim RNG.
fn xorshift(seed: u32) -> impl FnMut() -> f32 {
    let mut state = seed.max(1);
    move || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state as f32 / u32::MAX as f32
    }
}
