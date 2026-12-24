//! Crystals, in rocks and loose, glowing and lighting their surroundings in their kind's
//! colour (`render::crystal_color`). In a rock they show all over its surface, in cracks and
//! flecks the rock shader draws ([`RockMaterials`]), the more and the brighter the richer it is
//! ([`RockGlow`]). Loose
//! crystal pickups are small faceted gems, irregular polygons, extruded and bevelled, the bigger the
//! more units they are; compact ones are regular, a square block (condensed) or a six-pointed star
//! (fused), and glow hotter.

use std::f32::consts::TAU;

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
    Finish, LampPlace, LightPool, RockCrystals, RockTextures, SceneBuffers, SceneMaterial,
    SightFog, rock_scene_material, scene_material,
};
use crate::prospecting::KnownDeposits;
use crate::render::crystal_color;

/// Different gem shapes; each crystal picks one. Two of each corner count.
const GEM_VARIANTS: usize = 8;
/// Gem outlines have 3 to 6 corners.
const GEM_CORNERS: std::ops::RangeInclusive<usize> = 3..=6;
/// Visual radius (m) of a single loose unit of crystal. Its collider is every pickup's
/// (`PickupConfig::radius`).
const PICKUP_GEM_RADIUS: f32 = 0.2;
/// The same for a compact one, a little bigger so that its shape reads.
const COMPACT_GEM_RADIUS: f32 = 0.25;
/// A chunk of several units is this power of their number as big as a single one: a little
/// more than by volume, so that 2 and 6 units can be told apart...
const GEM_GROWTH: f32 = 0.4;
/// ...up to this many times as big (about 16 units), or it would dwarf a ship's modules.
const MAX_GEM_SCALE: f32 = 3.0;
/// The light of the crystals in a rock shines from its middle, this far (m) past its surface.
/// One per rock: every light costs per pixel. A motherlode's reaches much farther, so it is
/// told from afar.
const ROCK_LIGHT_REACH: f32 = 5.0;
const MOTHERLODE_LIGHT_REACH: f32 = 24.0;
/// A single loose unit's; a bigger gem's reaches as much further as it is bigger.
const PICKUP_LIGHT: LightPool = LightPool {
    radius: 1.5,
    brightness: 0.15,
    // Overwritten by its kind's.
    color: LinearRgba::BLACK,
};

pub fn plugin(app: &mut App) {
    app.register_type::<CrystalLooks>()
        .init_resource::<CrystalLooks>()
        .init_resource::<RockMaterials>()
        .add_systems(Startup, create_crystal_assets)
        .add_observer(add_pickup_gem)
        .add_systems(Update, (sync_deposits, size_gems));
}

/// How the crystals in rocks look (F2). The rock shader draws them (`crystal_surface` in
/// `lighting/scene_material.wesl`).
#[derive(Resource, Reflect, Debug, Clone, PartialEq)]
#[reflect(Resource)]
pub struct CrystalLooks {
    /// Half the width of the cracks they fill, as a share of the cells between them (about
    /// 1.6 m): on average, where they grow thickest.
    pub crack_width: f32,
    /// How far over the rock they grow (0..1): lower leaves longer stretches of plain stone.
    pub coverage: f32,
    /// The share of the small cells they fill as flecks, where they grow.
    pub fleck_share: f32,
    /// How bright they glow, against their kind's colour.
    pub glow: f32,
    /// How bright the stone right beside them glows, against them.
    pub halo: f32,
    /// How bright the light is that they cast on the rock's surroundings.
    pub light: f32,
}

impl Default for CrystalLooks {
    fn default() -> Self {
        Self {
            crack_width: 0.027,
            coverage: 0.62,
            fleck_share: 0.06,
            glow: 1.4,
            halo: 0.06,
            light: 0.5,
        }
    }
}

/// A kind's glowing material and the colour of its light.
struct KindLook {
    glowing: Handle<SceneMaterial>,
    light: LinearRgba,
}

#[derive(Resource)]
struct CrystalAssets {
    /// The size of a single unit.
    pickup_gems: Vec<Handle<Mesh>>,
    /// The gem of a compact kind, always the same: pressed, not grown.
    condensed_gem: Handle<Mesh>,
    fused_gem: Handle<Mesh>,
    /// In the order of [`CrystalKind::BY_WORTH`].
    kinds: [KindLook; CrystalKind::BY_WORTH.len()],
}

fn deposit_index(kind: DepositKind) -> usize {
    match kind {
        DepositKind::Common => 0,
        DepositKind::Rare => 1,
        DepositKind::Exotic => 2,
    }
}

impl CrystalAssets {
    fn look(&self, kind: CrystalKind) -> &KindLook {
        let index = CrystalKind::BY_WORTH
            .iter()
            .position(|&candidate| candidate == kind)
            .expect("every kind is in BY_WORTH");
        &self.kinds[index]
    }

    /// The gem a loose crystal of `kind` is drawn as; `seed` picks one of a mined kind's.
    fn gem(&self, kind: CrystalKind, seed: u64) -> Handle<Mesh> {
        match kind {
            CrystalKind::Common | CrystalKind::Rare | CrystalKind::Exotic => {
                pick(&self.pickup_gems, seed)
            }
            CrystalKind::Condensed => self.condensed_gem.clone(),
            CrystalKind::Fused => self.fused_gem.clone(),
        }
    }
}

fn create_crystal_assets(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<SceneMaterial>>,
    scene_buffers: Res<SceneBuffers>,
) {
    // Crystals are always visible, like the rocks they grow on (PLAN §7.3).
    let mut add = |base: StandardMaterial| {
        materials.add(scene_material(&scene_buffers, base, SightFog::Unfogged))
    };
    let mut random = xorshift(0x9e37_79b9);
    let corner_counts = GEM_CORNERS.cycle().take(GEM_VARIANTS);
    let pickup_gems = corner_counts
        .map(|corners| {
            let gem = gem_mesh(corners, &mut random);
            meshes.add(gem.scaled_by(Vec3::splat(PICKUP_GEM_RADIUS)))
        })
        .collect();
    let mut kind_look = |kind: CrystalKind| {
        let color = crystal_color(kind);
        let linear = color.to_linear();
        // Compact crystals glow hotter than the mined ones of their colour.
        let glow = match kind {
            CrystalKind::Common | CrystalKind::Rare | CrystalKind::Exotic => 4.0,
            CrystalKind::Condensed | CrystalKind::Fused => 9.0,
        };
        KindLook {
            glowing: add(StandardMaterial {
                base_color: color,
                emissive: linear * glow,
                ..default()
            }),
            light: linear * 1.4,
        }
    };
    let kinds = CrystalKind::BY_WORTH.map(&mut kind_look);
    let mut pressed_gem =
        |shape: Mesh| meshes.add(shape.scaled_by(Vec3::splat(COMPACT_GEM_RADIUS)));
    let condensed_gem = pressed_gem(condensed_gem_mesh());
    let fused_gem = pressed_gem(fused_gem_mesh());
    commands.insert_resource(CrystalAssets {
        pickup_gems,
        condensed_gem,
        fused_gem,
        kinds,
    });
}

fn pick(gems: &[Handle<Mesh>], seed: u64) -> Handle<Mesh> {
    let index = (seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 33) as usize % gems.len();
    gems[index].clone()
}

fn add_pickup_gem(
    add: On<Add<Pickup>>,
    assets: Option<Res<CrystalAssets>>,
    pickups: Query<&Pickup>,
    mut commands: Commands,
) {
    let (Some(assets), Ok(pickup)) = (assets, pickups.get(add.entity)) else {
        return;
    };
    match pickup {
        Pickup::Crystals { kind, .. } => {
            let look = assets.look(*kind);
            commands
                .entity(add.entity)
                .insert_if_new(Visibility::default())
                .with_child((
                    Name::new("Crystal gem"),
                    CrystalGem,
                    Mesh3d(assets.gem(*kind, add.entity.to_bits())),
                    MeshMaterial3d(look.glowing.clone()),
                    LightPool {
                        color: look.light,
                        ..PICKUP_LIGHT
                    },
                ));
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

/// The gem of a loose chunk of crystals, a child of its pickup, whose own transform would scale
/// its collider too.
#[derive(Component)]
struct CrystalGem;

/// How many times as big as a single unit's the gem of `units` is.
fn gem_scale(units: u32) -> f32 {
    (units.max(1) as f32).powf(GEM_GROWTH).min(MAX_GEM_SCALE)
}

/// Each gem is as big as its chunk, which shrinks when a ship takes a part of it.
fn size_gems(
    pickups: Query<(&Pickup, &Children), Changed<Pickup>>,
    mut gems: Query<(&mut Transform, &mut LightPool), With<CrystalGem>>,
) {
    for (pickup, children) in &pickups {
        let scale = gem_scale(pickup.units());
        for child in children {
            if let Ok((mut transform, mut light)) = gems.get_mut(*child) {
                transform.scale = Vec3::splat(scale);
                light.radius = PICKUP_LIGHT.radius * scale;
            }
        }
    }
}

/// What a rock's surface is drawn with, by the crystals in it.
#[derive(Resource)]
pub struct RockMaterials {
    bare: Handle<SceneMaterial>,
    /// By kind ([`deposit_index`]) and glow.
    glowing: [[Handle<SceneMaterial>; RockGlow::ALL.len()]; 3],
}

/// How richly a rock glows, by how rich it is. In steps, so rocks share their materials.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RockGlow {
    /// A fragment that keeps no rig busy.
    Faint,
    Poor,
    Fair,
    Rich,
    Motherlode,
}

impl RockGlow {
    const ALL: [RockGlow; 5] = [
        RockGlow::Faint,
        RockGlow::Poor,
        RockGlow::Fair,
        RockGlow::Rich,
        RockGlow::Motherlode,
    ];

    /// What a rock that keeps `drills_fed` ships' drills busy looks like.
    fn of(drills_fed: f32, crystal_config: &CrystalConfig) -> Self {
        if drills_fed >= crystal_config.motherlode_from {
            RockGlow::Motherlode
        } else if drills_fed >= 1.0 {
            RockGlow::Rich
        } else if drills_fed >= 0.75 {
            RockGlow::Fair
        } else if drills_fed >= 0.4 {
            RockGlow::Poor
        } else {
            RockGlow::Faint
        }
    }

    /// How much of the crystals `CrystalLooks` describes shows, and how brightly: 1 for a
    /// fair rock.
    fn strength(self) -> f32 {
        match self {
            RockGlow::Faint => 0.5,
            RockGlow::Poor => 0.7,
            RockGlow::Fair => 1.0,
            RockGlow::Rich => 1.3,
            RockGlow::Motherlode => 2.0,
        }
    }

    fn light_reach(self) -> f32 {
        match self {
            RockGlow::Faint | RockGlow::Poor | RockGlow::Fair | RockGlow::Rich => ROCK_LIGHT_REACH,
            RockGlow::Motherlode => MOTHERLODE_LIGHT_REACH,
        }
    }
}

/// How richly each rock glows.
#[derive(SystemParam)]
pub struct RockGlows<'w> {
    materials: Res<'w, RockMaterials>,
    crystal_config: Res<'w, CrystalConfig>,
    drill_config: Res<'w, DrillConfig>,
}

impl RockGlows<'_> {
    fn glow(&self, deposit: &CrystalDeposit) -> RockGlow {
        RockGlow::of(deposit.drills_fed(&self.drill_config), &self.crystal_config)
    }

    /// The material of a rock with `deposit`, if it holds any crystals.
    pub fn material(&self, deposit: Option<&CrystalDeposit>) -> &Handle<SceneMaterial> {
        match deposit {
            None => &self.materials.bare,
            Some(deposit) => {
                &self.materials.glowing[deposit_index(deposit.kind)][self.glow(deposit) as usize]
            }
        }
    }
}

impl FromWorld for RockMaterials {
    fn from_world(world: &mut World) -> Self {
        let scene_buffers = world.resource::<SceneBuffers>().clone();
        let textures = world.resource::<RockTextures>().clone();
        let mut materials = world.resource_mut::<Assets<SceneMaterial>>();
        let mut rock = |crystals| {
            let stone = Finish::STONE.apply(StandardMaterial {
                base_color: SURFACE_COLOR,
                ..default()
            });
            materials.add(rock_scene_material(
                &scene_buffers,
                stone,
                &textures,
                crystals,
            ))
        };
        let mut glowing = |kind: DepositKind| {
            RockGlow::ALL.map(|glow| {
                rock(RockCrystals::Glowing {
                    color: crystal_color(kind.crystal()).to_linear(),
                    strength: glow.strength(),
                })
            })
        };
        Self {
            glowing: [
                glowing(DepositKind::Common),
                glowing(DepositKind::Rare),
                glowing(DepositKind::Exotic),
            ],
            bare: rock(RockCrystals::None),
        }
    }
}

/// The light of the crystals in a rock, a child of its asteroid.
#[derive(Component)]
struct RockLight;

/// Keeps a rock's look and light on the deposit the local players know of in it: a rock shot at
/// grows poorer, a hidden vein found by a prospector shows. The light follows the looks (F2)
/// too.
#[allow(clippy::type_complexity)]
fn sync_deposits(
    assets: Option<Res<CrystalAssets>>,
    glows: RockGlows,
    looks: Res<CrystalLooks>,
    known_deposits: KnownDeposits,
    changed_surveys: Query<(), (With<LocalShip>, Changed<Survey>)>,
    mut rocks: Query<
        (
            Entity,
            Option<Ref<CrystalDeposit>>,
            Ref<AsteroidShape>,
            Option<&Children>,
            Option<&mut MeshMaterial3d<SceneMaterial>>,
        ),
        With<Asteroid>,
    >,
    mut rock_lights: Query<&mut LightPool, With<RockLight>>,
    mut commands: Commands,
) {
    let Some(assets) = assets else { return };
    let all_changed = looks.is_changed() || !changed_surveys.is_empty();
    for (rock, showing, shape, children, material) in &mut rocks {
        let deposit_changed = showing.is_some_and(|deposit| deposit.is_changed());
        if !(all_changed || deposit_changed || shape.is_changed()) {
            continue;
        }
        let Some(deposit) = known_deposits.in_rock(rock) else {
            continue;
        };
        let wanted = glows.material(Some(deposit));
        if let Some(mut material) = material
            && material.0 != *wanted
        {
            material.0 = wanted.clone();
        }
        let light = rock_light(
            glows.glow(deposit),
            &shape,
            assets.look(deposit.kind.crystal()),
            looks.light,
        );
        let light_child = children
            .into_iter()
            .flatten()
            .find(|&&child| rock_lights.contains(child));
        if let Some(mut pool) = light_child.and_then(|&child| rock_lights.get_mut(child).ok()) {
            *pool = light;
        } else {
            commands.spawn((
                Name::new("Rock light"),
                RockLight,
                LampPlace::WithinBody,
                light,
                Transform::from_translation(shape.centroid().extend(0.0)),
                ChildOf(rock),
            ));
        }
    }
}

/// The light of a rock that glows like `glow`, from its middle to past its surface.
fn rock_light(
    glow: RockGlow,
    shape: &AsteroidShape,
    look: &KindLook,
    brightness: f32,
) -> LightPool {
    let rock_radius = (shape.area() / std::f32::consts::PI).sqrt();
    LightPool {
        radius: rock_radius + glow.light_reach(),
        brightness: brightness * glow.strength(),
        color: look.light,
    }
}

/// A faceted gem of radius about 1: an irregular convex polygon with `corners` corners, extruded, with its top and
/// bottom faces bevelled inwards. Flat shaded, so each facet catches light on its own.
fn gem_mesh(corners: usize, random: &mut impl FnMut() -> f32) -> Mesh {
    // Irregular but convex enough: jittered angles, radii between 0.7 and 1.
    let outline: Vec<Vec2> = (0..corners)
        .map(|i| {
            let angle = (i as f32 + (random() - 0.5) * 0.6) / corners as f32 * TAU;
            Vec2::from_angle(angle) * (0.7 + 0.3 * random())
        })
        .collect();
    let half_height = 0.3 + 0.15 * random();
    let bevel = 0.55 + 0.15 * random();
    bevelled_mesh(&outline, half_height, bevel)
}

/// A pressed block: a square with narrow bevels.
fn condensed_gem_mesh() -> Mesh {
    let outline: Vec<Vec2> = (0..4)
        .map(|corner| Vec2::from_angle((corner as f32 + 0.5) * TAU / 4.0))
        .collect();
    bevelled_mesh(&outline, 0.45, 0.78)
}

/// Crystals grown into one: a six-pointed star rising to its middle.
fn fused_gem_mesh() -> Mesh {
    let outline: Vec<Vec2> = (0..12)
        .map(|corner| {
            let radius = if corner % 2 == 0 { 1.1 } else { 0.6 };
            Vec2::from_angle(corner as f32 * TAU / 12.0) * radius
        })
        .collect();
    bevelled_mesh(&outline, 0.45, 0.0)
}

/// `outline` (anticlockwise), `2 * half_height` thick, its top and bottom faces shrunk to `bevel`
/// of it; an outline that isn't convex has to come to a point, at a `bevel` of 0. Flat shaded.
fn bevelled_mesh(outline: &[Vec2], half_height: f32, bevel: f32) -> Mesh {
    let corners = outline.len();
    let ring = |z: f32, scale: f32| -> Vec<Vec3> {
        outline.iter().map(|p| (*p * scale).extend(z)).collect()
    };
    let middle = ring(0.0, 1.0);
    let top = ring(half_height, bevel);
    let bottom = ring(-half_height, bevel);

    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut add_face = |corners: &[Vec3]| {
        let normal = (corners[1] - corners[0])
            .cross(corners[2] - corners[0])
            .normalize_or(Vec3::Z);
        for i in 1..corners.len() - 1 {
            for corner in [corners[0], corners[i], corners[i + 1]] {
                positions.push(corner.to_array());
                normals.push(normal.to_array());
            }
        }
    };
    for i in 0..corners {
        let next = (i + 1) % corners;
        add_face(&[middle[i], middle[next], top[next], top[i]]);
        add_face(&[bottom[i], bottom[next], middle[next], middle[i]]);
    }
    add_face(&top);
    let reversed: Vec<Vec3> = bottom.iter().rev().copied().collect();
    add_face(&reversed);

    let vertex_count = positions.len() as u32;
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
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
