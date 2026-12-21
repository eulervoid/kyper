//! Minimal visuals: extruded polygons for ships and asteroids, a starfield far below,
//! a faint dust sheet and dust motes that show the light and the asteroids' shadows, and a faint
//! grid so motion is readable.
//!
//! Lighting traces the simulation's light model (`crate::lighting`), so the shadows drawn
//! are the shadows that hide ships. Ships, canisters, mines, seekers, sentries, grapplers,
//! scavengers and nests are drawn only in the views whose player sees or glimpses them, as
//! faintly as they are glimpsed (`crate::glimpse`).

use std::collections::HashMap;
use std::f32::consts::FRAC_PI_2;

use bevy::{
    app::{HierarchyPropagatePlugin, Propagate, PropagateSet},
    asset::RenderAssetUsages,
    camera::visibility::{RenderLayers, VisibilitySystems},
    ecs::system::SystemParam,
    mesh::{Indices, MeshTag, PrimitiveTopology},
    prelude::*,
};
use kyper_net::contacts::KnownContacts;
use kyper_sim::{
    TICK_HZ,
    arena::{ArenaConfig, GridCell},
    canister::canister_action,
    fitting::Module,
    prelude::*,
};

/// Crystal teal: crystals in general, the common kind, holds, mining rigs.
pub const CRYSTAL_COLOR: Color = Color::srgb(0.4, 1.0, 0.8);
pub const RARE_CRYSTAL_COLOR: Color = Color::srgb(1.0, 0.72, 0.28);
pub const EXOTIC_CRYSTAL_COLOR: Color = Color::srgb(0.85, 0.4, 1.0);
pub const MINING_RIG_COLOR: Color = CRYSTAL_COLOR;

/// The colour a kind of crystal glows in: its veins, pickups and canisters.
pub fn crystal_color(kind: CrystalKind) -> Color {
    match kind {
        CrystalKind::Common => CRYSTAL_COLOR,
        CrystalKind::Rare => RARE_CRYSTAL_COLOR,
        CrystalKind::Exotic => EXOTIC_CRYSTAL_COLOR,
    }
}
pub const SHIELD_CHARGE_COLOR: Color = Color::srgb(0.45, 0.8, 1.0);
pub const REPAIR_KIT_COLOR: Color = Color::srgb(1.0, 0.6, 0.25);
/// Rocket orange: rockets, their exhaust and their pickups.
pub const ROCKET_COLOR: Color = Color::srgb(1.0, 0.5, 0.25);
/// Signal pink: probes, their pickups and their scan rings.
pub const PROBE_COLOR: Color = Color::srgb(1.0, 0.45, 0.75);
/// A dropped mine's, red like the mines' lights.
pub const MINE_COLOR: Color = Color::srgb(1.0, 0.22, 0.3);
/// A burning flare is white-hot.
pub const FLARE_COLOR: Color = Color::srgb(1.0, 0.95, 0.7);
pub const SMOKE_COLOR: Color = Color::srgb(0.75, 0.78, 0.82);
pub const DECOY_COLOR: Color = Color::srgb(1.0, 0.8, 0.2);
/// Laser red: the mining laser's beam and its glow.
pub const MINING_LASER_COLOR: Color = Color::srgb(1.0, 0.3, 0.22);
/// The bolts' yellow: the cannon and its pickup.
pub const CANNON_COLOR: Color = Color::srgb(1.0, 0.8, 0.4);
pub const CHARGE_CANNON_COLOR: Color = Color::srgb(0.8, 0.55, 1.0);
/// Hazard yellow-green: the grenade launcher, its pickup and its shells.
pub const GRENADE_LAUNCHER_COLOR: Color = Color::srgb(0.8, 1.0, 0.3);
/// Pale steel: a module found as gear, its pickup and its mote on the salvage beam.
pub const MODULE_COLOR: Color = Color::srgb(0.85, 0.9, 1.0);

pub const BEAM_Z: f32 = 0.4;
/// Height of the reference grid, just below the ships.
const GRID_Z: f32 = -0.3;
/// Height of the dust sheet, just below the grid.
const DUST_Z: f32 = -0.35;
/// Dust motes float in a slab around the plane, for a little parallax, and around the
/// lamps' cones (1 m up, `kyper_sim::ConeLamp`), so beams pass through them.
const DUST_MOTE_Z: std::ops::Range<f32> = -1.0..2.0;
/// How bright a mote is in the star's light: faint, so open space stays dark, but the star's
/// shadows show as darker stretches of space.
const DUST_MOTE_STARLIT: Color = Color::srgb(0.22, 0.21, 0.2);
/// Motes per square metre.
const DUST_MOTE_DENSITY: f32 = 0.12;

use crate::{
    LocalShip, LocalShips,
    camera::PlayerView,
    glimpse::DrawnClarity,
    guards::{GuardModelAssets, insert_guard_model},
    gun::Barrel,
    input::{BeamLock, ControlledShip},
    lighting::{
        Finish, GlowMaterial, LightPool, MediaGrid, OcclusionLooks, RockTexture, SceneBuffers,
        SceneMaterial, SightFog, additive_glow, rock_scene_material, scene_material,
    },
    models::{Model, ModelLamp, Models, SENTRY_HEAD_SEAT, SHIP_TURRET_SEAT},
    ship_model::{ShipModelAssets, ShipModelPart, insert_ship_model, module_mesh, thruster_layout},
    thruster::{Thruster, Thrusters},
};

use crate::asteroid_mesh;

pub fn plugin(app: &mut App) {
    app.insert_resource(ClearColor(Color::srgb(0.0, 0.0, 0.0)))
        .init_resource::<RevealAll>()
        .init_resource::<SolidMaterials>()
        .init_gizmo_group::<PointerGizmos<0>>()
        .init_gizmo_group::<PointerGizmos<1>>()
        .init_gizmo_group::<SightGizmos<0>>()
        .init_gizmo_group::<SightGizmos<1>>()
        // `apply_sight` puts each observable on the layers of the views that draw it, with
        // how faintly each draws it, and its children (thrusters, beams, lamps, shields)
        // follow.
        .add_plugins((
            HierarchyPropagatePlugin::<RenderLayers>::new(PostUpdate),
            HierarchyPropagatePlugin::<MeshTag>::new(PostUpdate),
        ))
        .configure_sets(
            PostUpdate,
            (
                PropagateSet::<RenderLayers>::default(),
                PropagateSet::<MeshTag>::default(),
            )
                .before(VisibilitySystems::CheckVisibility),
        )
        .add_observer(add_asteroid_visuals)
        .add_observer(add_projectile_visuals)
        .add_observer(add_pickup_visuals)
        .add_observer(add_mine_visuals)
        .add_observer(add_seeker_visuals)
        .add_observer(add_probe_visuals)
        .add_observer(add_flare_visuals)
        .add_observer(add_decoy_visuals)
        .add_observer(add_sentry_visuals)
        .add_observer(add_grappler_visuals)
        .add_observer(add_scavenger_visuals)
        .add_observer(add_nest_visuals)
        .add_observer(add_transport_visuals)
        .add_observer(add_extraction_zone_visuals)
        .add_observer(add_beam_lights)
        .add_systems(Update, apply_starlit_dust)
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
                configure_sight_gizmos,
            ),
        )
        .add_systems(
            Update,
            (
                draw_reference,
                (
                    add_ship_visuals,
                    rebuild_ship_models,
                    swap_turret_models,
                    orient_turrets,
                )
                    .chain(),
                toggle_reveal_all,
                apply_sight.after(crate::glimpse::ease_drawn_clarity),
                draw_beams::<0>,
                draw_beams::<1>,
                light_beams,
                blink_armed_mines,
                point_seeker_flames,
                aim_sentries,
                fill_nests,
                (
                    show_transports,
                    flash_warp_ins,
                    draw_transports,
                    draw_warp_in_flashes,
                )
                    .chain(),
                draw_evac_pointers::<0>,
                draw_evac_pointers::<1>,
                draw_aim_tick::<0>,
                draw_aim_tick::<1>,
                draw_heading_tick::<0>,
                draw_heading_tick::<1>,
                draw_charge_lines::<0>,
                draw_charge_lines::<1>,
            ),
        )
        .add_systems(
            Update,
            (
                draw_probe_scans::<0>,
                draw_probe_scans::<1>,
                draw_own_decoys::<0>,
                draw_own_decoys::<1>,
                draw_track_pointers::<0>,
                draw_track_pointers::<1>,
                draw_guard_arrival_pointers::<0>,
                draw_guard_arrival_pointers::<1>,
                draw_zone_pointers::<0>,
                draw_zone_pointers::<1>,
            ),
        )
        .add_systems(Update, flicker_flares);
}

/// Shared materials of the solid meshes.
#[derive(Resource)]
struct SolidMaterials {
    asteroid: Handle<SceneMaterial>,
    mine: Handle<SceneMaterial>,
    mine_light: Handle<SceneMaterial>,
    seeker: Handle<SceneMaterial>,
    seeker_flame: Handle<SceneMaterial>,
    probe: Handle<SceneMaterial>,
    probe_light: Handle<SceneMaterial>,
    flare: Handle<SceneMaterial>,
    decoy_light: Handle<SceneMaterial>,
    grappler: Handle<SceneMaterial>,
    grappler_lens: Handle<SceneMaterial>,
    scavenger: Handle<SceneMaterial>,
    scavenger_lens: Handle<SceneMaterial>,
    nest: Handle<SceneMaterial>,
    nest_store: Handle<SceneMaterial>,
    local_ship: ShipMaterials,
    other_ship: ShipMaterials,
    /// A GuardShip's turret: dark, the barrel in the Guards' accent.
    guard_ship: ShipMaterials,
}

pub(crate) const LOCAL_SHIP_COLOR: Color = Color::srgb(0.3, 0.8, 1.0);
const OTHER_SHIP_COLOR: Color = Color::srgb(1.0, 0.4, 0.3);

struct ShipMaterials {
    color: Color,
    /// The models' team paint (see `models`): the hull's livery and the turret's barrel.
    hull_paint: Handle<SceneMaterial>,
    turret_paint: Handle<SceneMaterial>,
}

impl SolidMaterials {
    fn of_ship(&self, is_local: bool, is_guard: bool) -> &ShipMaterials {
        match (is_guard, is_local) {
            (true, _) => &self.guard_ship,
            (false, true) => &self.local_ship,
            (false, false) => &self.other_ship,
        }
    }
}

impl FromWorld for SolidMaterials {
    fn from_world(world: &mut World) -> Self {
        let scene_buffers = world.resource::<SceneBuffers>().clone();
        let scene = |world: &mut World, base: StandardMaterial, sight_fog: SightFog| {
            world
                .resource_mut::<Assets<SceneMaterial>>()
                .add(scene_material(&scene_buffers, base, sight_fog))
        };
        let lit = |world: &mut World,
                   finish: Finish,
                   color: Color,
                   emissive: LinearRgba,
                   sight_fog: SightFog| {
            let base = finish.apply(StandardMaterial {
                base_color: color,
                emissive,
                ..default()
            });
            scene(world, base, sight_fog)
        };
        let ship = |world: &mut World, color: Color| {
            let turret_color = color.mix(&Color::WHITE, 0.45);
            ShipMaterials {
                color,
                // The livery is paint, barely glowing; the turret's barrel glows more, so
                // its heading reads at a glance.
                hull_paint: lit(
                    world,
                    Finish::PAINT,
                    color,
                    color.to_linear() * 0.08,
                    SightFog::Fogged,
                ),
                turret_paint: lit(
                    world,
                    Finish::PAINT,
                    turret_color,
                    turret_color.to_linear() * 0.3,
                    SightFog::Fogged,
                ),
            }
        };
        let rock_texture = world.resource::<RockTexture>().clone();
        Self {
            asteroid: world
                .resource_mut::<Assets<SceneMaterial>>()
                .add(rock_scene_material(
                    &scene_buffers,
                    Finish::STONE.apply(StandardMaterial {
                        base_color: asteroid_mesh::SURFACE_COLOR,
                        ..default()
                    }),
                    &rock_texture,
                )),
            mine: lit(
                world,
                Finish::HULL,
                Color::srgb(0.35, 0.33, 0.32),
                LinearRgba::BLACK,
                SightFog::Fogged,
            ),
            mine_light: scene(
                world,
                StandardMaterial {
                    base_color: Color::WHITE,
                    emissive: LinearRgba::rgb(14.0, 1.5, 0.6),
                    unlit: true,
                    ..default()
                },
                SightFog::Fogged,
            ),
            seeker: lit(
                world,
                Finish::HULL,
                Color::srgb(0.45, 0.2, 0.18),
                LinearRgba::rgb(0.08, 0.0, 0.0),
                SightFog::Fogged,
            ),
            seeker_flame: scene(
                world,
                StandardMaterial {
                    base_color: Color::WHITE,
                    emissive: LinearRgba::rgb(10.0, 3.0, 0.4),
                    unlit: true,
                    ..default()
                },
                SightFog::Fogged,
            ),
            probe: lit(
                world,
                Finish::HULL,
                Color::srgb(0.32, 0.3, 0.33),
                LinearRgba::BLACK,
                SightFog::Fogged,
            ),
            probe_light: scene(
                world,
                StandardMaterial {
                    base_color: Color::WHITE,
                    emissive: LinearRgba::from(PROBE_COLOR) * 8.0,
                    unlit: true,
                    ..default()
                },
                SightFog::Fogged,
            ),
            // Unfogged: a flare is a light everyone sees from afar.
            flare: scene(
                world,
                StandardMaterial {
                    base_color: Color::WHITE,
                    emissive: LinearRgba::from(FLARE_COLOR) * 30.0,
                    unlit: true,
                    ..default()
                },
                SightFog::Unfogged,
            ),
            decoy_light: scene(
                world,
                StandardMaterial {
                    base_color: Color::WHITE,
                    emissive: LinearRgba::from(DECOY_COLOR) * 8.0,
                    unlit: true,
                    ..default()
                },
                SightFog::Fogged,
            ),
            grappler: lit(
                world,
                Finish::HULL,
                Color::srgb(0.3, 0.36, 0.3),
                LinearRgba::BLACK,
                SightFog::Fogged,
            ),
            grappler_lens: scene(
                world,
                StandardMaterial {
                    base_color: Color::WHITE,
                    emissive: LinearRgba::rgb(2.0, 7.0, 9.0),
                    unlit: true,
                    ..default()
                },
                SightFog::Fogged,
            ),
            scavenger: lit(
                world,
                Finish::HULL,
                Color::srgb(0.5, 0.4, 0.22),
                LinearRgba::BLACK,
                SightFog::Fogged,
            ),
            scavenger_lens: scene(
                world,
                StandardMaterial {
                    base_color: Color::WHITE,
                    emissive: LinearRgba::rgb(9.0, 5.0, 0.8),
                    unlit: true,
                    ..default()
                },
                SightFog::Fogged,
            ),
            nest: lit(
                world,
                Finish::STONE,
                Color::srgb(0.36, 0.3, 0.24),
                LinearRgba::BLACK,
                SightFog::Fogged,
            ),
            nest_store: scene(
                world,
                StandardMaterial {
                    base_color: CRYSTAL_COLOR,
                    emissive: LinearRgba::rgb(0.6, 2.0, 1.4),
                    ..default()
                },
                SightFog::Fogged,
            ),
            local_ship: ship(world, LOCAL_SHIP_COLOR),
            other_ship: ship(world, OTHER_SHIP_COLOR),
            guard_ship: ShipMaterials {
                color: crate::guards::GUARD_LIGHT,
                hull_paint: lit(
                    world,
                    Finish::PAINT,
                    Color::srgb(0.035, 0.038, 0.045),
                    LinearRgba::BLACK,
                    SightFog::Fogged,
                ),
                turret_paint: lit(
                    world,
                    Finish::HULL,
                    Color::srgb(0.1, 0.1, 0.12),
                    crate::guards::GUARD_ACCENT.to_linear() * 0.4,
                    SightFog::Fogged,
                ),
            },
        }
    }
}

/// How bright the dust sheet is in the star's light: a faint haze, so starlit space reads
/// apart from the star's shadows, which stay black.
const DUST_STARLIT: Color = Color::srgb(0.055, 0.05, 0.044);

/// Faint, additive dust sheet just below the plane. It glows softly where light sources
/// (ship lights, searchlights, flashes) reach it, and faintly in the star's light, so the
/// star's shadows show in open space; out of the view's sight it shows the fog of war
/// (`OcclusionLooks`), hiding part of the stars behind.
fn spawn_dust(
    mut commands: Commands,
    arena: Res<ArenaConfig>,
    grid: Res<MediaGrid>,
    scene_buffers: Res<SceneBuffers>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<GlowMaterial>>,
) {
    commands.spawn((
        Name::new("Dust"),
        Mesh3d(meshes.add(Circle::new(arena.radius + 60.0).mesh().resolution(128))),
        MeshMaterial3d(
            materials.add(
                GlowMaterial::new(
                    &grid,
                    &scene_buffers,
                    Color::BLACK,
                    DUST_STARLIT,
                    Color::srgb(0.057, 0.063, 0.074),
                )
                .into_ground(),
            ),
        ),
        Transform::from_xyz(0.0, 0.0, DUST_Z),
        DustSheet,
    ));
}

/// The dust sheet, which the fog of war is drawn on.
#[derive(Component)]
struct DustSheet;

/// Keep the dust sheet's starlit haze on `OcclusionLooks::starlit_dust` (F2).
fn apply_starlit_dust(
    looks: Res<OcclusionLooks>,
    sheets: Query<&MeshMaterial3d<GlowMaterial>, With<DustSheet>>,
    mut materials: ResMut<Assets<GlowMaterial>>,
) {
    if !looks.is_changed() {
        return;
    }
    for handle in &sheets {
        if let Some(mut material) = materials.get_mut(&handle.0) {
            material.set_star_color(DUST_STARLIT.to_linear() * looks.starlit_dust);
        }
    }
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

/// Tiny dust motes scattered over the arena, the media's specks: dark on their own, they
/// catch the lamps and faintly the star, so headlight beams and their shadows read as
/// volumes, and star shadows show in space. One static mesh of small quads, lit from the
/// media grid (`GlowMaterial`).
fn spawn_dust_motes(
    mut commands: Commands,
    arena: Res<ArenaConfig>,
    grid: Res<MediaGrid>,
    scene_buffers: Res<SceneBuffers>,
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
        positions.extend(
            [[-half, -half], [half, -half], [half, half], [-half, half]]
                .map(|[x, y]| [center.x + x, center.y + y, z]),
        );
        indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    let normals = vec![[0.0, 0.0, 1.0]; positions.len()];
    let mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
    .with_inserted_indices(Indices::U32(indices));
    commands.spawn((
        Name::new("Dust motes"),
        Mesh3d(meshes.add(mesh)),
        MeshMaterial3d(materials.add(GlowMaterial::new(
            &grid,
            &scene_buffers,
            Color::BLACK,
            DUST_MOTE_STARLIT,
            Color::srgb(1.37, 1.48, 1.65),
        ))),
        Transform::default(),
    ));
}

/// The grid's lines, a little either side of each cell's edge.
const GRID_LINE_HALF_WIDTH: f32 = 0.06;
/// A pixel of the HUD's font, written on the plane, in metres.
const GRID_LABEL_PIXEL: f32 = 0.25;
/// From a cell's corner to its label.
const GRID_LABEL_INSET: f32 = 1.5;

/// Very faint coordinate grid over the arena (`GridCell`), so motion is readable and
/// places can be named: its lines and, in each cell's north-west corner, the cell's name
/// in the HUD's font. Additive meshes, a little brighter where lit; they never occlude the
/// dust or stars. They cover the whole arena, so every view sees them.
fn spawn_grid(
    mut commands: Commands,
    grid: Res<MediaGrid>,
    scene_buffers: Res<SceneBuffers>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<GlowMaterial>>,
) {
    let edges =
        (0..=GridCell::COUNT).map(|index| index as f32 * GridCell::SIZE - GridCell::HALF_EXTENT);
    let extent = GridCell::HALF_EXTENT + GRID_LINE_HALF_WIDTH;
    let lines = edges.flat_map(|edge| {
        [
            Rect::new(
                edge - GRID_LINE_HALF_WIDTH,
                -extent,
                edge + GRID_LINE_HALF_WIDTH,
                extent,
            ),
            Rect::new(
                -extent,
                edge - GRID_LINE_HALF_WIDTH,
                extent,
                edge + GRID_LINE_HALF_WIDTH,
            ),
        ]
    });
    let font = grid_label_font();
    let labels = GridCell::all().flat_map(|cell| {
        let top_left = Vec2::new(
            cell.min().x + GRID_LABEL_INSET,
            cell.max().y - GRID_LABEL_INSET,
        );
        label_pixels(&font, &cell.to_string())
            .into_iter()
            .map(move |(column, row)| {
                let min =
                    top_left + Vec2::new(column as f32, -(row as f32 + 1.0)) * GRID_LABEL_PIXEL;
                Rect::from_corners(min, min + GRID_LABEL_PIXEL)
            })
    });
    let line_color = Color::srgb(0.012, 0.016, 0.024);
    // Twice as bright, so they read at a glance.
    let label_color = Color::srgb(0.024, 0.032, 0.048);
    for (name, rects, color) in [
        ("Grid lines", lines.collect::<Vec<_>>(), line_color),
        ("Grid labels", labels.collect(), label_color),
    ] {
        commands.spawn((
            Name::new(name),
            Mesh3d(meshes.add(flat_mesh(&rects))),
            MeshMaterial3d(materials.add(GlowMaterial::new(
                &grid,
                &scene_buffers,
                color,
                color,
                color,
            ))),
            Transform::from_xyz(0.0, 0.0, GRID_Z),
        ));
    }
}

/// Departure Mono, the HUD's font (`ui::UiFont`), for the grid's labels: they are drawn
/// pixel by pixel into the grid's mesh, so they need its glyphs before its asset loads.
fn grid_label_font() -> ab_glyph::FontRef<'static> {
    ab_glyph::FontRef::try_from_slice(include_bytes!("../assets/fonts/DepartureMono-Regular.otf"))
        .expect("the bundled font parses")
}

/// The pixels `text` covers at the font's native size (`ui::TEXT`), as (column, row) from
/// the top left of what it covers.
fn label_pixels(font: &ab_glyph::FontRef, text: &str) -> Vec<(u32, u32)> {
    use ab_glyph::{Font, ScaleFont};
    let scaled = font.as_scaled(crate::ui::TEXT);
    let mut pixels = Vec::new();
    let mut pen_x = 0.0;
    for character in text.chars() {
        let mut glyph = scaled.scaled_glyph(character);
        glyph.position = ab_glyph::point(pen_x, scaled.ascent());
        pen_x += scaled.h_advance(glyph.id);
        let Some(outlined) = font.outline_glyph(glyph) else {
            continue;
        };
        let bounds = outlined.px_bounds();
        outlined.draw(|x, y, coverage| {
            if coverage > 0.5 {
                pixels.push((
                    bounds.min.x as i32 + x as i32,
                    bounds.min.y as i32 + y as i32,
                ));
            }
        });
    }
    let left = pixels.iter().map(|&(x, _)| x).min().unwrap_or_default();
    let top = pixels.iter().map(|&(_, y)| y).min().unwrap_or_default();
    pixels
        .into_iter()
        .map(|(x, y)| ((x - left) as u32, (y - top) as u32))
        .collect()
}

/// A mesh of rectangles in the plane, facing up.
fn flat_mesh(rects: &[Rect]) -> Mesh {
    quads_mesh(rects.iter().map(|rect| rect_corners(*rect)))
}

/// A rectangle's corners, counter-clockwise from its minimum.
fn rect_corners(rect: Rect) -> [Vec2; 4] {
    [
        rect.min,
        Vec2::new(rect.max.x, rect.min.y),
        rect.max,
        Vec2::new(rect.min.x, rect.max.y),
    ]
}

/// A mesh of quads in the plane (corners counter-clockwise), facing up.
fn quads_mesh(quads: impl IntoIterator<Item = [Vec2; 4]>) -> Mesh {
    let positions: Vec<[f32; 3]> = quads
        .into_iter()
        .flat_map(|quad| quad.map(|corner| [corner.x, corner.y, 0.0]))
        .collect();
    let indices = (0..positions.len() as u32 / 4)
        .flat_map(|quad| {
            let base = quad * 4;
            [base, base + 1, base + 2, base, base + 2, base + 3]
        })
        .collect();
    let normals = vec![[0.0, 0.0, 1.0]; positions.len()];
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
    .with_inserted_indices(Indices::U32(indices))
}

/// An extraction zone's rim: this many dashes round it, this wide (m) either side of it.
const ZONE_RIM_DASHES: u32 = 48;
const ZONE_RIM_HALF_WIDTH: f32 = 0.15;
/// Its name, written in its middle in the HUD's font: a pixel of it, in metres.
const ZONE_LABEL_PIXEL: f32 = 0.5;
/// Like the evac colour, but quiet: it is always there.
const ZONE_COLOR: Color = Color::srgb(0.16, 0.085, 0.022);

/// An extraction zone, drawn on the plane like the grid, from the start: a dashed rim in a
/// quiet evac colour, and its name (its grid cell's) in its middle.
fn add_extraction_zone_visuals(
    add: On<Add<ExtractionZone>>,
    zones: Query<&ExtractionZone>,
    grid: Res<MediaGrid>,
    scene_buffers: Res<SceneBuffers>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<GlowMaterial>>,
) {
    let Ok(zone) = zones.get(add.entity) else {
        return;
    };
    let step = std::f32::consts::TAU / ZONE_RIM_DASHES as f32;
    let (inner, outer) = (
        zone.radius - ZONE_RIM_HALF_WIDTH,
        zone.radius + ZONE_RIM_HALF_WIDTH,
    );
    let dashes = (0..ZONE_RIM_DASHES).map(|index| {
        let from = Vec2::from_angle(index as f32 * step);
        let to = Vec2::from_angle((index as f32 + 0.5) * step);
        [from * inner, from * outer, to * outer, to * inner]
    });
    let pixels = label_pixels(&grid_label_font(), &zone.cell().to_string());
    let size = pixels
        .iter()
        .fold(UVec2::ZERO, |size, &(column, row)| {
            size.max(UVec2::new(column + 1, row + 1))
        })
        .as_vec2()
        * ZONE_LABEL_PIXEL;
    let top_left = Vec2::new(-size.x, size.y) * 0.5;
    let label = pixels.into_iter().map(|(column, row)| {
        let min = top_left + Vec2::new(column as f32, -(row as f32 + 1.0)) * ZONE_LABEL_PIXEL;
        rect_corners(Rect::from_corners(min, min + ZONE_LABEL_PIXEL))
    });
    commands.entity(add.entity).insert((
        Mesh3d(meshes.add(quads_mesh(dashes.chain(label)))),
        MeshMaterial3d(materials.add(GlowMaterial::new(
            &grid,
            &scene_buffers,
            ZONE_COLOR,
            ZONE_COLOR,
            ZONE_COLOR,
        ))),
        Transform::from_translation(zone.centre.extend(GRID_Z)),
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
            let color = deep_blue
                .lerp(violet, b)
                .lerp(teal, (a - 0.5).max(0.0) * 1.5);
            // Mostly dark, with soft brighter clouds.
            let brightness = ((a - 0.3) * 1.8).clamp(0.0, 1.0).powi(2) * 1.6;
            let rgb = color * brightness;
            data.extend([rgb.x, rgb.y, rgb.z].map(|c| (c.clamp(0.0, 1.0) * 255.0) as u8));
            data.push(255);
        }
    }
    let image = Image::new(
        Extent3d {
            width: SIZE,
            height: SIZE,
            depth_or_array_layers: 1,
        },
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
        let mut h = (x as u32).wrapping_mul(0x8da6_b343)
            ^ (y as u32).wrapping_mul(0xd816_3841)
            ^ seed.wrapping_mul(0xcb1a_b31f);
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

/// Depths (m) of the star dots below the plane.
const STAR_DEPTH: std::ops::Range<f32> = 60.0..460.0;
/// Star dots are dimmed in this many layers by depth, one material per layer and shade.
const STAR_LAYERS: usize = 6;
/// Brightness of the deepest layer; the nearest is at full brightness.
const DEEPEST_STAR_BRIGHTNESS: f32 = 0.2;

/// Distant stars far below the playfield; they parallax gently as the camera moves, and
/// the deeper they are, the dimmer.
fn spawn_starfield(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let mesh = meshes.add(Sphere::new(1.0).mesh().ico(0).unwrap());
    let shades = [
        LinearRgba::from(Color::srgb(0.75, 0.8, 1.0)),
        LinearRgba::from(Color::srgb(1.0, 0.92, 0.8)),
        LinearRgba::from(Color::srgb(0.9, 0.9, 0.95)),
    ];
    // Per layer, nearest first: each shade, falling off geometrically with depth.
    let layers: Vec<[Handle<StandardMaterial>; 3]> = (0..STAR_LAYERS)
        .map(|layer| {
            let depth_share = layer as f32 / (STAR_LAYERS - 1) as f32;
            let brightness = DEEPEST_STAR_BRIGHTNESS.powf(depth_share);
            shades.map(|shade| {
                materials.add(StandardMaterial {
                    base_color: (shade * brightness).with_alpha(1.0).into(),
                    unlit: true,
                    ..default()
                })
            })
        })
        .collect();
    let mut random = decoration_random(0x9e37_79b9);
    for _ in 0..2500 {
        let depth_share = random();
        let depth = STAR_DEPTH.start + depth_share * (STAR_DEPTH.end - STAR_DEPTH.start);
        let spread = 250.0 + depth * 0.6;
        let position = Vec3::new(
            (random() - 0.5) * 2.0 * spread,
            (random() - 0.5) * 2.0 * spread,
            -depth,
        );
        // Mostly faint pinpricks about a pixel across from the follow camera, a few
        // brighter ones. Smaller dots would only be hit now and then by TAA's jittered
        // samples, which averages them away.
        let size = (depth + 70.0) * 0.0006 * (1.0 + 2.5 * random().powi(6));
        commands.spawn((
            Name::new("Star dot"),
            Mesh3d(mesh.clone()),
            MeshMaterial3d(
                layers[((depth_share * STAR_LAYERS as f32) as usize).min(STAR_LAYERS - 1)]
                    [(random() * 3.0) as usize % 3]
                    .clone(),
            ),
            Transform::from_translation(position).with_scale(Vec3::splat(size)),
        ));
    }
}

/// Debug: draw everything regardless of what the local ship can see (F4).
#[derive(Resource, Default)]
pub struct RevealAll(pub(crate) bool);

/// What each local player sees, and how clearly each view draws it ([`DrawnClarity`]). Each
/// split-screen view draws what its own player sees, as single player would: the other
/// local ship too only if theirs sees it.
#[derive(SystemParam)]
pub struct LocalSight<'w, 's> {
    reveal: Res<'w, RevealAll>,
    views: Query<'w, 's, &'static PlayerView>,
    drawn: Query<'w, 's, &'static DrawnClarity>,
}

impl LocalSight<'_, '_> {
    /// How clearly `view` draws `entity` (0..1): its own ship and everything while revealed
    /// fully, observables by their [`DrawnClarity`], anything else not at all.
    pub fn clarity(&self, view: &PlayerView, entity: Entity) -> f32 {
        if self.reveal.0 || view.ship == entity {
            return 1.0;
        }
        self.drawn
            .get(entity)
            .ok()
            .and_then(|drawn| drawn.0.get(view.index).copied())
            .unwrap_or(0.0)
    }

    /// Whether `view` draws `entity` at all.
    pub fn draws(&self, view: &PlayerView, entity: Entity) -> bool {
        self.clarity(view, entity) > 0.0
    }

    /// The render layers of the views that draw `entity`: what to draw it on.
    pub fn layers_drawing(&self, entity: Entity) -> RenderLayers {
        self.layers_where(|view| self.draws(view, entity))
    }

    /// The render layers of the views for which `drawn` holds, or of all views when
    /// revealed. Without views (no match on), layer 0, which every camera draws.
    pub fn layers_where(&self, mut drawn: impl FnMut(&PlayerView) -> bool) -> RenderLayers {
        if self.views.is_empty() {
            return RenderLayers::default();
        }
        let layers = self
            .views
            .iter()
            .filter(|view| self.reveal.0 || drawn(view))
            .map(|view| PlayerView::own_layer(view.index));
        RenderLayers::from_iter(layers)
    }
}

fn toggle_reveal_all(keys: Res<ButtonInput<KeyCode>>, mut reveal: ResMut<RevealAll>) {
    if keys.just_pressed(KeyCode::F4) {
        reveal.0 = !reveal.0;
        info!("reveal all: {}", reveal.0);
    }
}

/// Draw ships, canisters, mines, seekers, sentries, grapplers, scavengers and nests only in
/// the views that draw them (clarity above 0), children included (`Propagate`), and as
/// faintly as each view draws them (their `MeshTag`, propagated likewise); hide inactive
/// ships in every view.
fn apply_sight(
    sight: LocalSight,
    mut observables: Query<
        (
            Entity,
            &mut Visibility,
            Option<&mut Propagate<RenderLayers>>,
            Option<&mut Propagate<MeshTag>>,
            Option<&DrawnClarity>,
            Has<ShipInactive>,
        ),
        With<Observable>,
    >,
    mut commands: Commands,
) {
    for (entity, mut visibility, layers, tag, drawn, inactive) in &mut observables {
        visibility.set_if_neq(if inactive {
            Visibility::Hidden
        } else {
            Visibility::Inherited
        });
        let drawing = Propagate(sight.layers_drawing(entity));
        match layers {
            Some(mut layers) => {
                layers.set_if_neq(drawing);
            }
            None => {
                commands.entity(entity).insert(drawing);
            }
        }
        let faintness = Propagate(drawn.copied().unwrap_or_default().mesh_tag());
        match tag {
            Some(mut tag) => {
                tag.set_if_neq(faintness);
            }
            None => {
                commands.entity(entity).insert(faintness);
            }
        }
    }
}

/// Bolts are yellow; a charge cannon's shot is violet, and bigger the more it charged.
#[derive(Resource)]
struct ProjectileAssets {
    mesh: Handle<Mesh>,
    bolt: Handle<SceneMaterial>,
    charged: Handle<SceneMaterial>,
    shell_mesh: Handle<Mesh>,
    shell: Handle<SceneMaterial>,
    rocket_mesh: Handle<Mesh>,
    rocket: Handle<SceneMaterial>,
}

fn create_projectile_assets(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<SceneMaterial>>,
    scene_buffers: Res<SceneBuffers>,
) {
    let mut glowing = |base: StandardMaterial| {
        materials.add(scene_material(&scene_buffers, base, SightFog::Fogged))
    };
    commands.insert_resource(ProjectileAssets {
        // Capsules are aligned with local Y, which is the projectile's direction of travel.
        mesh: meshes.add(Capsule3d::new(0.08, 0.9)),
        bolt: glowing(StandardMaterial {
            base_color: CANNON_COLOR,
            emissive: LinearRgba::rgb(12.0, 6.0, 1.5),
            unlit: true,
            ..default()
        }),
        charged: glowing(StandardMaterial {
            base_color: CHARGE_CANNON_COLOR,
            emissive: LinearRgba::rgb(9.0, 5.0, 16.0),
            unlit: true,
            ..default()
        }),
        // A round, fat slug, slower than a bolt and easy to tell from one.
        shell_mesh: meshes.add(Capsule3d::new(0.2, 0.25)),
        shell: glowing(StandardMaterial {
            base_color: GRENADE_LAUNCHER_COLOR,
            emissive: LinearRgba::rgb(5.0, 7.0, 1.2),
            unlit: true,
            ..default()
        }),
        // A long, thin body with a white-hot tail.
        rocket_mesh: meshes.add(Capsule3d::new(0.13, 0.7)),
        rocket: glowing(StandardMaterial {
            base_color: ROCKET_COLOR,
            emissive: LinearRgba::rgb(9.0, 3.6, 1.0),
            unlit: true,
            ..default()
        }),
    });
}

/// Projectiles glow yellow and light up what they fly past.
const PROJECTILE_LIGHT: LightPool = LightPool {
    radius: 3.0,
    brightness: 1.2,
    color: LinearRgba::rgb(1.7, 1.15, 0.35),
};
/// A rocket's motor lights up a wide patch, orange, so it is seen coming.
const ROCKET_LIGHT: LightPool = LightPool {
    radius: 6.0,
    brightness: 1.8,
    color: LinearRgba::rgb(1.9, 0.9, 0.3),
};
/// A shell lights up a wider patch, in its yellow-green, so it is seen coming.
const SHELL_LIGHT: LightPool = LightPool {
    radius: 4.0,
    brightness: 1.2,
    color: LinearRgba::rgb(1.2, 1.6, 0.35),
};

fn add_projectile_visuals(
    add: On<Add<Projectile>>,
    assets: Option<Res<ProjectileAssets>>,
    projectiles: Query<(&Projectile, &Transform)>,
    mut commands: Commands,
) {
    let (Some(assets), Ok((projectile, transform))) = (assets, projectiles.get(add.entity)) else {
        return;
    };
    let (mesh, material, light, scale) = match projectile.kind {
        ProjectileKind::Bolt => (&assets.mesh, assets.bolt.clone(), PROJECTILE_LIGHT, 1.0),
        ProjectileKind::Charged { charge } => {
            let light = LightPool {
                radius: PROJECTILE_LIGHT.radius * (1.0 + charge),
                brightness: PROJECTILE_LIGHT.brightness * (1.0 + charge),
                color: LinearRgba::rgb(1.2, 0.8, 1.9),
            };
            (
                &assets.mesh,
                assets.charged.clone(),
                light,
                1.3 + 1.7 * charge,
            )
        }
        ProjectileKind::Shell => (&assets.shell_mesh, assets.shell.clone(), SHELL_LIGHT, 1.0),
        ProjectileKind::Rocket => (
            &assets.rocket_mesh,
            assets.rocket.clone(),
            ROCKET_LIGHT,
            1.0,
        ),
    };
    commands.entity(add.entity).insert((
        Mesh3d(mesh.clone()),
        MeshMaterial3d(material),
        light,
        transform.with_scale(Vec3::new(scale, 1.0 + 0.5 * (scale - 1.0), scale)),
    ));
}

struct PickupLook {
    mesh: Handle<Mesh>,
    material: Handle<SceneMaterial>,
}

/// One look per kind of item and weapon pickup: shield charges are small glowing blue
/// cells, repair kits small orange boxes, cannons stubby yellow blocks, charge cannons
/// long violet rods, grenade launchers short, fat yellow-green drums. Modules are small
/// pale steel copies of their own model (`ship_model::module_mesh`), so a core reads
/// apart from an engine. Crystal pickups are gems (`crate::crystals`).
#[derive(Resource)]
struct PickupAssets {
    shield_charge: PickupLook,
    repair_kit: PickupLook,
    basic_probe: PickupLook,
    drone_probe: PickupLook,
    rocket: PickupLook,
    mine: PickupLook,
    flare: PickupLook,
    smoke: PickupLook,
    decoy: PickupLook,
    mining_rig: PickupLook,
    mining_laser: PickupLook,
    cannon: PickupLook,
    charge_cannon: PickupLook,
    grenade_launcher: PickupLook,
    modules: HashMap<Module, PickupLook>,
}

/// A module pickup is its module this much smaller: a core about as long as a cannon.
const MODULE_PICKUP_SCALE: f32 = 0.6;

fn create_pickup_assets(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<SceneMaterial>>,
    scene_buffers: Res<SceneBuffers>,
    config: Res<PickupConfig>,
    module_config: Res<ModuleConfig>,
) {
    let radius = config.radius;
    let mut glowing = |base_color: Color, emissive: LinearRgba| {
        let base = StandardMaterial {
            base_color,
            emissive,
            ..default()
        };
        materials.add(scene_material(&scene_buffers, base, SightFog::Fogged))
    };
    let module_material = glowing(MODULE_COLOR, LinearRgba::rgb(1.6, 1.8, 2.2));
    commands.insert_resource(PickupAssets {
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
        basic_probe: PickupLook {
            mesh: meshes.add(
                Sphere::new(radius * 0.6)
                    .mesh()
                    .ico(1)
                    .expect("a small ico sphere"),
            ),
            material: glowing(PROBE_COLOR, LinearRgba::rgb(4.0, 1.4, 2.6)),
        },
        drone_probe: PickupLook {
            mesh: meshes.add(
                Cylinder::new(radius * 0.9, radius * 0.5)
                    .mesh()
                    .resolution(6)
                    .build()
                    .rotated_by(Quat::from_rotation_x(FRAC_PI_2)),
            ),
            material: glowing(PROBE_COLOR, LinearRgba::rgb(4.0, 1.4, 2.6)),
        },
        rocket: PickupLook {
            mesh: meshes.add(Capsule3d::new(radius * 0.35, radius * 2.0)),
            material: glowing(ROCKET_COLOR, LinearRgba::rgb(4.0, 1.6, 0.5)),
        },
        mine: PickupLook {
            mesh: meshes.add(
                Sphere::new(radius * 0.7)
                    .mesh()
                    .ico(0)
                    .expect("a small ico sphere"),
            ),
            material: glowing(MINE_COLOR, LinearRgba::rgb(4.0, 0.6, 0.8)),
        },
        flare: PickupLook {
            // Axis along Y: a short stick.
            mesh: meshes.add(
                Cylinder::new(radius * 0.3, radius * 1.8)
                    .mesh()
                    .resolution(6)
                    .build(),
            ),
            material: glowing(FLARE_COLOR, LinearRgba::rgb(4.0, 3.6, 2.4)),
        },
        smoke: PickupLook {
            // Axis along Y: a squat can.
            mesh: meshes.add(
                Cylinder::new(radius * 0.6, radius * 1.2)
                    .mesh()
                    .resolution(8)
                    .build(),
            ),
            material: glowing(SMOKE_COLOR, LinearRgba::rgb(1.6, 1.7, 1.9)),
        },
        decoy: PickupLook {
            mesh: meshes.add(
                Cylinder::new(radius * 0.8, radius * 0.4)
                    .mesh()
                    .resolution(4)
                    .build()
                    .rotated_by(Quat::from_rotation_x(FRAC_PI_2)),
            ),
            material: glowing(DECOY_COLOR, LinearRgba::rgb(4.0, 3.0, 0.6)),
        },
        mining_rig: PickupLook {
            mesh: meshes.add(Cuboid::new(radius * 1.4, radius * 1.1, radius * 0.8)),
            material: glowing(MINING_RIG_COLOR, LinearRgba::rgb(0.8, 2.0, 1.6)),
        },
        mining_laser: PickupLook {
            // Axis along Y: a thin rod, the emitter.
            mesh: meshes.add(
                Cylinder::new(radius * 0.4, radius * 2.6)
                    .mesh()
                    .resolution(8)
                    .build(),
            ),
            material: glowing(MINING_LASER_COLOR, LinearRgba::rgb(4.0, 0.7, 0.5)),
        },
        cannon: PickupLook {
            mesh: meshes.add(Cuboid::new(radius * 1.0, radius * 2.0, radius * 0.7)),
            material: glowing(CANNON_COLOR, LinearRgba::rgb(4.0, 2.6, 0.8)),
        },
        charge_cannon: PickupLook {
            mesh: meshes.add(Cuboid::new(radius * 0.8, radius * 3.0, radius * 0.8)),
            material: glowing(CHARGE_CANNON_COLOR, LinearRgba::rgb(3.0, 1.6, 5.0)),
        },
        grenade_launcher: PickupLook {
            // Axis along Y, so it reads as a short, fat barrel from above.
            mesh: meshes.add(
                Cylinder::new(radius * 0.75, radius * 1.6)
                    .mesh()
                    .resolution(10)
                    .build(),
            ),
            material: glowing(GRENADE_LAUNCHER_COLOR, LinearRgba::rgb(2.6, 3.4, 0.8)),
        },
        modules: Module::ALL
            .into_iter()
            .map(|module| {
                let look = PickupLook {
                    mesh: meshes.add(
                        module_mesh(module, &module_config)
                            .scaled_by(Vec3::splat(MODULE_PICKUP_SCALE)),
                    ),
                    material: module_material.clone(),
                };
                (module, look)
            })
            .collect(),
    });
}

fn add_pickup_visuals(
    add: On<Add<Pickup>>,
    assets: Option<Res<PickupAssets>>,
    pickups: Query<&Pickup>,
    mut commands: Commands,
) {
    let (Some(assets), Ok(pickup)) = (assets, pickups.get(add.entity)) else {
        return;
    };
    let look = match pickup {
        Pickup::Crystals { .. } => return,
        Pickup::Item(ItemKind::ShieldCharge) => &assets.shield_charge,
        Pickup::Item(ItemKind::RepairKit) => &assets.repair_kit,
        Pickup::Item(ItemKind::BasicProbe) => &assets.basic_probe,
        Pickup::Item(ItemKind::DroneProbe) => &assets.drone_probe,
        Pickup::Item(ItemKind::Rocket) => &assets.rocket,
        Pickup::Item(ItemKind::Mine) => &assets.mine,
        Pickup::Item(ItemKind::Flare) => &assets.flare,
        Pickup::Item(ItemKind::Smoke) => &assets.smoke,
        Pickup::Item(ItemKind::Decoy) => &assets.decoy,
        Pickup::Item(ItemKind::MiningRig) => &assets.mining_rig,
        Pickup::Weapon(WeaponKind::Cannon) => &assets.cannon,
        Pickup::Weapon(WeaponKind::ChargeCannon) => &assets.charge_cannon,
        Pickup::Weapon(WeaponKind::GrenadeLauncher) => &assets.grenade_launcher,
        Pickup::Weapon(WeaponKind::MiningLaser) => &assets.mining_laser,
        Pickup::Module(module) => &assets.modules[module],
    };
    commands.entity(add.entity).insert((
        Mesh3d(look.mesh.clone()),
        MeshMaterial3d(look.material.clone()),
    ));
}

/// The warning light on top of a mine, lit while it is armed.
#[derive(Component)]
struct MineLight;

/// The light the glowing bits of hazards cast around them, in their glow's colour.
const MINE_LIGHT: LightPool = LightPool {
    radius: 3.0,
    brightness: 0.5,
    color: LinearRgba::rgb(1.9, 0.25, 0.1),
};
const SEEKER_FLAME_LIGHT: LightPool = LightPool {
    radius: 3.0,
    brightness: 0.5,
    color: LinearRgba::rgb(1.8, 0.6, 0.12),
};
const GRAPPLER_LENS_LIGHT: LightPool = LightPool {
    radius: 3.0,
    brightness: 0.35,
    color: LinearRgba::rgb(0.4, 1.4, 1.8),
};
const SCAVENGER_LENS_LIGHT: LightPool = LightPool {
    radius: 3.0,
    brightness: 0.35,
    color: LinearRgba::rgb(1.8, 1.0, 0.2),
};

/// A faceted ball with a warning light on top. Both stay hidden with the mine itself, so
/// the light never gives away a mine no local player can see.
fn add_mine_visuals(
    add: On<Add<Mine>>,
    config: Res<MineConfig>,
    materials: Res<SolidMaterials>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let body = meshes.add(Sphere::new(config.radius).mesh().ico(1).unwrap());
    let light = meshes.add(Sphere::new(config.radius * 0.45).mesh().ico(1).unwrap());
    commands
        .entity(add.entity)
        .insert((Mesh3d(body), MeshMaterial3d(materials.mine.clone())))
        .with_child((
            MineLight,
            Mesh3d(light),
            MeshMaterial3d(materials.mine_light.clone()),
            Transform::from_xyz(0.0, 0.0, config.radius * 0.8),
            Visibility::Hidden,
            children![MINE_LIGHT],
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
            Mine::Settling { .. } | Mine::Idle => false,
            Mine::Armed { detonate_tick } => {
                let period = if detonate_tick.saturating_sub(tick.0) < 16 {
                    4
                } else {
                    8
                };
                tick.0 % period < period / 2
            }
        };
        for &child in children {
            if let Ok(mut visibility) = lights.get_mut(child) {
                visibility.set_if_neq(if on {
                    Visibility::Inherited
                } else {
                    Visibility::Hidden
                });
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
    commands
        .entity(add.entity)
        .insert((Mesh3d(body), MeshMaterial3d(materials.grappler.clone())))
        .with_children(|parent| {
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
                children![GRAPPLER_LENS_LIGHT],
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
    commands
        .entity(add.entity)
        .insert((Mesh3d(body), MeshMaterial3d(materials.scavenger.clone())))
        .with_children(|parent| {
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
                children![SCAVENGER_LENS_LIGHT],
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
        Cylinder::new(radius, radius * 0.6)
            .mesh()
            .resolution(6)
            .build()
            .rotated_by(Quat::from_rotation_x(FRAC_PI_2)),
    );
    let store = meshes.add(Sphere::new(radius * 0.45).mesh().ico(1).unwrap());
    commands
        .entity(add.entity)
        .insert((Mesh3d(hive), MeshMaterial3d(materials.nest.clone())))
        .with_child((
            NestStore,
            Mesh3d(store),
            MeshMaterial3d(materials.nest_store.clone()),
            Transform::from_xyz(0.0, 0.0, radius * 0.3).with_scale(Vec3::ZERO),
        ));
}

/// The store grows with the crystals in the nest.
fn fill_nests(
    nests: Query<(&Nest, &Children), Changed<Nest>>,
    mut stores: Query<&mut Transform, With<NestStore>>,
) {
    for (nest, children) in &nests {
        let scale = match nest.crystals.units() {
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

/// A probe: a small dark ball (a basic probe) or a hexagonal disc with four thrusters (a
/// drone), with a pink signal lamp on top.
fn add_probe_visuals(
    add: On<Add<Probe>>,
    config: Res<ProbeConfig>,
    probes: Query<&Probe>,
    materials: Res<SolidMaterials>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let Ok(probe) = probes.get(add.entity) else {
        return;
    };
    let radius = config.radius;
    let lamp = (
        Mesh3d(meshes.add(Sphere::new(radius * 0.45).mesh().ico(1).unwrap())),
        MeshMaterial3d(materials.probe_light.clone()),
        Transform::from_xyz(0.0, 0.0, radius * 0.8),
    );
    let mut entity = commands.entity(add.entity);
    match probe.kind {
        ProbeKind::Basic => {
            let body = meshes.add(Sphere::new(radius).mesh().ico(1).unwrap());
            entity.insert((Mesh3d(body), MeshMaterial3d(materials.probe.clone())));
        }
        ProbeKind::Drone { .. } => {
            let disc = radius * 1.3;
            let body = meshes.add(
                Cylinder::new(disc, radius * 0.8)
                    .mesh()
                    .resolution(6)
                    .build()
                    .rotated_by(Quat::from_rotation_x(FRAC_PI_2)),
            );
            let layout = [Vec2::X, Vec2::Y, Vec2::NEG_X, Vec2::NEG_Y]
                .map(|exhaust| Thruster {
                    position: exhaust * disc,
                    exhaust,
                    size: 0.3,
                    gimbal: 0.0,
                })
                .to_vec();
            entity.insert((
                Mesh3d(body),
                MeshMaterial3d(materials.probe.clone()),
                Thrusters {
                    layout,
                    color: PROBE_COLOR,
                },
            ));
        }
    }
    entity.with_child(lamp);
}

/// A flare's glow: discs (radius in m, brightness) added on top of each other, a soft
/// halo round its white-hot core, so it reads from afar in open space, where its light
/// has nothing to fall on. It flickers.
const FLARE_GLOW: [(f32, f32); 3] = [(0.6, 1.2), (1.5, 0.45), (3.2, 0.15)];

/// The glow of a burning flare, which flickers.
#[derive(Component)]
struct FlareGlow;

/// A flare: a small white-hot ball in a glowing halo. Its light is the sim's
/// (`LightSource`, `crate::lighting`).
fn add_flare_visuals(
    add: On<Add<Flare>>,
    config: Res<FlareConfig>,
    materials: Res<SolidMaterials>,
    scene_buffers: Res<SceneBuffers>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut scene_materials: ResMut<Assets<SceneMaterial>>,
) {
    let body = meshes.add(Sphere::new(config.radius).mesh().ico(1).unwrap());
    let glow = commands
        .spawn((
            FlareGlow,
            Transform::default(),
            Visibility::default(),
            ChildOf(add.entity),
        ))
        .id();
    for (index, (radius, brightness)) in FLARE_GLOW.into_iter().enumerate() {
        let color = LinearRgba::from(FLARE_COLOR) * brightness;
        commands.spawn((
            Mesh3d(meshes.add(Circle::new(radius))),
            MeshMaterial3d(scene_materials.add(scene_material(
                &scene_buffers,
                additive_glow(color),
                SightFog::Unfogged,
            ))),
            // Stacked a little apart, above the plane, so they don't fight.
            Transform::from_xyz(0.0, 0.0, 0.3 + index as f32 * 0.01),
            ChildOf(glow),
        ));
    }
    commands
        .entity(add.entity)
        .insert((Mesh3d(body), MeshMaterial3d(materials.flare.clone())));
}

/// Flares flicker: their glow breathes in size, a little unevenly.
fn flicker_flares(time: Res<Time>, mut glows: Query<(&ChildOf, &mut Transform), With<FlareGlow>>) {
    let secs = time.elapsed_secs();
    for (parent, mut transform) in &mut glows {
        // Each flare out of step with the others.
        let phase = (parent.0.index_u32() % 17) as f32;
        let flicker = 1.0 + 0.08 * (secs * 23.0 + phase).sin() + 0.05 * (secs * 37.0 + phase).sin();
        transform.scale = Vec3::new(flicker, flicker, 1.0);
    }
}

/// A decoy: a small dark diamond with an amber lamp on top and one thruster at its tail,
/// to look busy.
fn add_decoy_visuals(
    add: On<Add<Decoy>>,
    config: Res<DecoyConfig>,
    materials: Res<SolidMaterials>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let radius = config.radius;
    let body = meshes.add(
        Cylinder::new(radius * 1.2, radius * 0.7)
            .mesh()
            .resolution(4)
            .build()
            .rotated_by(Quat::from_rotation_x(FRAC_PI_2)),
    );
    let lamp = (
        Mesh3d(meshes.add(Sphere::new(radius * 0.6).mesh().ico(1).unwrap())),
        MeshMaterial3d(materials.decoy_light.clone()),
        Transform::from_xyz(0.0, 0.0, radius * 0.7),
    );
    commands
        .entity(add.entity)
        .insert((Mesh3d(body), MeshMaterial3d(materials.probe.clone())))
        .with_child(lamp);
}

/// A marker ring round each of a player's own probes (radius, m), so a small, dark probe
/// can be found against the stars, and how faint the ring of its scan range is.
const PROBE_MARKER_RADIUS: f32 = 0.7;
const PROBE_MARKER_ALPHA: f32 = 0.7;
const PROBE_RANGE_ALPHA: f32 = 0.1;
/// An arrow from a probe towards each ship it pinged: this long (m), shown this long (s)
/// after the ping, fading. Scans come every 0.5 s, so a ship that stays found keeps its
/// arrow.
const PING_ARROW_LENGTH: f32 = 2.2;
const PING_ARROW_SECS: f32 = 0.9;
/// Alarm red, like the arrows to rival transports.
const PING_ARROW_COLOR: Color = Color::srgb(1.0, 0.28, 0.22);

/// Around each of the view's own probes: a marker ring, a faint ring where its scan
/// reaches, and an arrow towards each tracked ship in its range (`crate::tracking`).
fn draw_probe_scans<const VIEW: usize>(
    mut gizmos: Gizmos<PointerGizmos<VIEW>>,
    tick: Res<SimTick>,
    config: Res<ProbeConfig>,
    views: Query<&PlayerView>,
    probes: Query<(&Probe, &Transform)>,
    known_contacts: KnownContacts,
) {
    let Some(view) = views.iter().find(|view| view.index == VIEW) else {
        return;
    };
    let pings: Vec<(Vec2, f32)> = known_contacts
        .of(view.ship)
        .into_iter()
        .filter(|contact| crate::tracking::is_tracked(contact, tick.0))
        .map(|contact| {
            let age_secs = tick.0.saturating_sub(contact.tick) as f32 / TICK_HZ as f32;
            (contact.position, age_secs)
        })
        .filter(|(_, age_secs)| *age_secs < PING_ARROW_SECS)
        .collect();
    for (probe, transform) in &probes {
        if probe.owner != view.ship {
            continue;
        }
        let here = transform.translation.truncate();
        let centre = Isometry3d::from_translation(here.extend(BEAM_Z));
        gizmos
            .circle(
                centre,
                PROBE_MARKER_RADIUS,
                PROBE_COLOR.with_alpha(PROBE_MARKER_ALPHA),
            )
            .resolution(16);
        gizmos
            .circle(
                centre,
                config.scan_range,
                PROBE_COLOR.with_alpha(PROBE_RANGE_ALPHA),
            )
            .resolution(96);
        for &(position, age_secs) in &pings {
            let offset = position - here;
            if offset.length() > config.scan_range {
                continue;
            }
            let Some(direction) = offset.try_normalize() else {
                continue;
            };
            let start = here + direction * (PROBE_MARKER_RADIUS + 0.2);
            let end = start + direction * PING_ARROW_LENGTH;
            let alpha = 1.0 - age_secs / PING_ARROW_SECS;
            gizmos
                .arrow(
                    start.extend(BEAM_Z),
                    end.extend(BEAM_Z),
                    PING_ARROW_COLOR.with_alpha(alpha),
                )
                .with_tip_length(0.6);
        }
    }
}

/// A marker ring round each of the view's own decoys, as round its probes, in the decoy's
/// amber, so the player can find it.
fn draw_own_decoys<const VIEW: usize>(
    mut gizmos: Gizmos<PointerGizmos<VIEW>>,
    views: Query<&PlayerView>,
    decoys: Query<(&Decoy, &Transform)>,
) {
    let Some(view) = views.iter().find(|view| view.index == VIEW) else {
        return;
    };
    for (decoy, transform) in &decoys {
        if decoy.owner != view.ship {
            continue;
        }
        let centre = Isometry3d::from_translation(transform.translation.truncate().extend(BEAM_Z));
        gizmos
            .circle(
                centre,
                PROBE_MARKER_RADIUS,
                DECOY_COLOR.with_alpha(PROBE_MARKER_ALPHA),
            )
            .resolution(16);
    }
}

/// The thruster flame of a seeker, shown while it hunts or searches.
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
    let flame = meshes.add(Cone {
        radius: config.radius * 0.75,
        height: config.radius * SEEKER_FLAME_LENGTH,
    });
    commands
        .entity(add.entity)
        .insert((Mesh3d(body), MeshMaterial3d(materials.seeker.clone())))
        .with_child((
            SeekerFlame,
            Mesh3d(flame),
            MeshMaterial3d(materials.seeker_flame.clone()),
            Transform::default(),
            Visibility::Hidden,
            children![SEEKER_FLAME_LIGHT],
        ));
}

/// While a seeker hunts, its flame points away from the target (where it thrusts) and
/// flickers. While it searches, the flame points away from where it is headed and is
/// shorter and sputters, so a searching seeker reads apart from a hunting one. The seeker
/// body spins freely, so the flame's local transform undoes the spin.
fn point_seeker_flames(
    time: Res<Time>,
    config: Res<SeekerConfig>,
    seekers: Query<(&Seeker, &Transform, &Children), Without<SeekerFlame>>,
    targets: Query<&Transform, Without<SeekerFlame>>,
    mut flames: Query<(&mut Transform, &mut Visibility), With<SeekerFlame>>,
) {
    for (seeker, transform, children) in &seekers {
        let here = transform.translation.truncate();
        let thrust = match *seeker {
            Seeker::Hunting { target, .. } => targets
                .get(target)
                .ok()
                .and_then(|target| (target.translation.truncate() - here).try_normalize())
                .map(|towards| {
                    (
                        towards,
                        1.0,
                        0.85 + 0.15 * (time.elapsed_secs() * 47.0).sin(),
                    )
                }),
            Seeker::Searching { point, .. } => (point - here).try_normalize().map(|towards| {
                (
                    towards,
                    0.55,
                    0.7 + 0.3 * (time.elapsed_secs() * 11.0).sin().abs(),
                )
            }),
            Seeker::Drifting { .. } | Seeker::Spent => None,
        };
        for &child in children {
            let Ok((mut flame, mut visibility)) = flames.get_mut(child) else {
                continue;
            };
            let Some((towards, size, flicker)) = thrust else {
                visibility.set_if_neq(Visibility::Hidden);
                continue;
            };
            visibility.set_if_neq(Visibility::Inherited);
            let flicker = size * flicker;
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
pub struct SentryHead;

/// The base clamped to the rock, with its warning beacon, and the head on top that
/// carries the gun and the searchlight. All of it stays hidden with the sentry itself.
fn add_sentry_visuals(add: On<Add<Sentry>>, models: Res<Models>, mut commands: Commands) {
    let mut sentry = commands.entity(add.entity);
    models.insert_visuals(Model::SentryBase, &mut sentry, None);
    sentry.with_children(|parent| {
        let mut head = parent.spawn((
            SentryHead,
            Transform::from_xyz(0.0, 0.0, SENTRY_HEAD_SEAT),
            Visibility::default(),
        ));
        models.insert_visuals(Model::SentryHead, &mut head, None);
    });
}

/// Turn sentry heads to their aim; a dead sentry's lamps (beacon and searchlight) go dark.
fn aim_sentries(
    sentries: Query<(&Sentry, &Children)>,
    mut heads: Query<(&mut Transform, &Children), With<SentryHead>>,
    mut lamps: Query<&mut Visibility, With<ModelLamp>>,
) {
    for (sentry, children) in &sentries {
        let aim = match *sentry {
            Sentry::Active { aim, .. } => Some(aim),
            Sentry::Dead => None,
        };
        let lamp_visibility = if aim.is_some() {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        for &child in children {
            if let Ok(mut visibility) = lamps.get_mut(child) {
                visibility.set_if_neq(lamp_visibility);
            }
            let Ok((mut transform, head_children)) = heads.get_mut(child) else {
                continue;
            };
            if let Some(aim) = aim {
                transform.rotation = Quat::from_rotation_z(aim);
            }
            for &part in head_children {
                if let Ok(mut visibility) = lamps.get_mut(part) {
                    visibility.set_if_neq(lamp_visibility);
                }
            }
        }
    }
}

/// Gizmos drawn for what a view's player sees. One group per view, on that view's own
/// render layer: gizmos ignore `Visibility` and the layers `apply_sight` sets, so each
/// view checks `LocalSight` itself and draws only on its own layer.
#[derive(Default, Reflect, GizmoConfigGroup)]
pub(crate) struct SightGizmos<const VIEW: usize>;

fn configure_sight_gizmos(mut store: ResMut<GizmoConfigStore>) {
    fn configure<const VIEW: usize>(store: &mut GizmoConfigStore) {
        store.config_mut::<SightGizmos<VIEW>>().0.render_layers =
            RenderLayers::layer(PlayerView::own_layer(VIEW));
    }
    configure::<0>(&mut store);
    configure::<1>(&mut store);
}

fn add_transport_visuals(add: On<Add<Transport>>, models: Res<Models>, mut commands: Commands) {
    models.insert_visuals(Model::Transport, &mut commands.entity(add.entity), None);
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

/// A transport's warp-in, as far as the client has shown it.
#[derive(Component)]
enum WarpInShown {
    /// Seen warping in along this lane: it flashes once the transport is there.
    Pending(Lane),
    /// Flashed. A transport warps in once, so a rollback correction that takes it back to
    /// warping in and through again shows nothing new.
    Flashed,
}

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
    transports: Query<(Entity, &Transport, Option<&WarpInShown>), Changed<Transport>>,
) {
    for (entity, transport, shown) in &transports {
        match (transport.state, shown) {
            (TransportState::WarpingIn { lane, .. }, None | Some(WarpInShown::Pending(_))) => {
                commands.entity(entity).insert(WarpInShown::Pending(lane));
            }
            (
                TransportState::Waiting { .. } | TransportState::Loading { .. },
                Some(WarpInShown::Pending(lane)),
            ) => {
                commands.entity(entity).insert((
                    WarpInShown::Flashed,
                    WarpInFlash {
                        lane: *lane,
                        started_secs: time.elapsed_secs(),
                    },
                ));
            }
            (
                TransportState::Aborted { .. }
                | TransportState::Departing { .. }
                | TransportState::Hauling { .. }
                | TransportState::LeavingEmpty { .. },
                Some(WarpInShown::Pending(_)),
            ) => {
                commands.entity(entity).remove::<WarpInShown>();
            }
            (_, Some(WarpInShown::Flashed))
            | (
                TransportState::Waiting { .. }
                | TransportState::Loading { .. }
                | TransportState::Aborted { .. }
                | TransportState::Departing { .. }
                | TransportState::Hauling { .. }
                | TransportState::LeavingEmpty { .. },
                None,
            ) => {}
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
        let glow = LinearRgba::from(evac_color(local_ships.0.contains(&transport.caller)))
            * (1.0 + 8.0 * fade * fade);
        let lane = flash.lane;
        let across = lane.direction().perp() * config.lane_width * 0.5 * fade;
        for offset in [-1.0, -0.5, 0.0, 0.5, 1.0] {
            let side = across * offset;
            gizmos.line(
                (lane.start + side).extend(BEAM_Z),
                (lane.end + side).extend(BEAM_Z),
                glow.with_alpha(fade),
            );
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
/// the beacon pulse at its end; the docking ring while it waits, or the load bar while it
/// is loaded over a tether; and a hull bar.
fn draw_transports(
    mut gizmos: Gizmos,
    time: Res<Time>,
    tick: Res<SimTick>,
    config: Res<TransportConfig>,
    local_ships: Res<LocalShips>,
    transports: Query<(&Transport, &Transform)>,
) {
    for (transport, transform) in &transports {
        // Drawn once for all views: any local player's transport counts as ours.
        let color = evac_color(local_ships.0.contains(&transport.caller));
        let center = transform.translation.truncate();
        match transport.state {
            TransportState::WarpingIn { lane, warp_tick } => {
                let lane_isometry = Isometry3d::new(
                    lane.centre().extend(BEAM_Z),
                    Quat::from_rotation_z(lane.rotation().as_radians()),
                );
                gizmos.rect(
                    lane_isometry,
                    Vec2::new(config.lane_width, lane.length()),
                    color.with_alpha(0.7),
                );
                let remaining =
                    warp_tick.saturating_sub(tick.0) as f32 / config.telegraph_ticks.max(1) as f32;
                let filled = lane.length() * (1.0 - remaining).clamp(0.0, 1.0);
                let across = lane.direction().perp() * config.lane_width * 0.5;
                let mut along = 0.0;
                while along <= filled {
                    let point = lane.start + lane.direction() * along;
                    gizmos.line(
                        (point - across).extend(BEAM_Z),
                        (point + across).extend(BEAM_Z),
                        color.with_alpha(0.35),
                    );
                    along += LANE_FILL_SPACING;
                }
                let beacon = Isometry3d::from_translation(transport.beacon.extend(BEAM_Z));
                gizmos.circle(beacon, 0.6, color);
                for i in 0..3 {
                    let phase = (time.elapsed_secs() * 0.6 + i as f32 / 3.0).fract();
                    gizmos
                        .circle(
                            beacon,
                            1.0 + phase * (config.half_size.y + config.docking_range),
                            color.with_alpha(0.5 * (1.0 - phase)),
                        )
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
            // A load bar beside the hull, filling towards the level at which it leaves,
            // while it takes cargo. Its shield shows only in how it takes hits
            // (`crate::shield`), so there is no hull bar.
            TransportState::Loading { .. } | TransportState::Hauling { .. }
                if transport.state.takes_cargo(tick.0) =>
            {
                let start = center + Vec2::new(-config.half_size.y, config.half_size.y + 1.5);
                let full = Vec2::X * config.half_size.y * 2.0;
                let filled =
                    (transport.load().units() as f32 / config.capacity().max(1) as f32).min(1.0);
                gizmos.line(
                    start.extend(BEAM_Z),
                    (start + full).extend(BEAM_Z),
                    Color::srgba(0.4, 0.4, 0.4, 0.5),
                );
                gizmos.line(
                    start.extend(BEAM_Z),
                    (start + full * filled).extend(BEAM_Z),
                    CRYSTAL_COLOR,
                );
            }
            TransportState::Aborted { .. }
            | TransportState::Loading { .. }
            | TransportState::Departing { .. }
            | TransportState::Hauling { .. }
            | TransportState::LeavingEmpty { .. } => {}
        }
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

/// The aim tick: a short hairline across the turret's heading, this far out (m) and this
/// long, faint in the ship's colour. Like a mark on a protractor rather than a crosshair.
const AIM_TICK_DISTANCE: f32 = 5.0;
const AIM_TICK_LENGTH: f32 = 0.9;
const AIM_TICK_ALPHA: f32 = 0.35;

/// Where the view's own ship is aiming, as a radial tick past its hull.
fn draw_aim_tick<const VIEW: usize>(
    mut gizmos: Gizmos<PointerGizmos<VIEW>>,
    views: Query<&PlayerView>,
    ships: Query<(&Turret, &Transform, Has<LocalShip>), (With<Ship>, Without<ShipInactive>)>,
    materials: Res<SolidMaterials>,
) {
    let Some(view) = views.iter().find(|view| view.index == VIEW) else {
        return;
    };
    let Ok((turret, transform, is_local)) = ships.get(view.ship) else {
        return;
    };
    let color = if is_local {
        materials.local_ship.color
    } else {
        materials.other_ship.color
    };
    let direction = turret.direction();
    let center = transform.translation.truncate();
    let start = center + direction * AIM_TICK_DISTANCE;
    let end = start + direction * AIM_TICK_LENGTH;
    gizmos.line(
        start.extend(BEAM_Z),
        end.extend(BEAM_Z),
        color.with_alpha(AIM_TICK_ALPHA),
    );
}

/// The heading tick: with point-and-burn steering, a short hairline across where the hull
/// is turning to, at the aim tick's distance, while it still has this far (rad) to go. It
/// lies across the direction, so it doesn't read as an aim tick.
const HEADING_TICK_MIN_ANGLE: f32 = 0.1;
const HEADING_TICK_LENGTH: f32 = 1.0;
const HEADING_TICK_ALPHA: f32 = 0.6;

/// Where the view's own ship is turning to with [`Steering::Point`]: a slow hull shows
/// it took the stick before it gets there.
fn draw_heading_tick<const VIEW: usize>(
    mut gizmos: Gizmos<PointerGizmos<VIEW>>,
    views: Query<&PlayerView>,
    ships: Query<(&ShipInput, &Transform, Has<LocalShip>), (With<Ship>, Without<ShipInactive>)>,
    materials: Res<SolidMaterials>,
) {
    let Some(view) = views.iter().find(|view| view.index == VIEW) else {
        return;
    };
    let Ok((input, transform, is_local)) = ships.get(view.ship) else {
        return;
    };
    let target = match input.steering {
        Steering::Point {
            thrust,
            heading: PointHeading::FollowThrust,
        } => thrust.try_normalize(),
        Steering::Point {
            heading: PointHeading::Hold,
            ..
        }
        | Steering::Absolute { .. }
        | Steering::Relative { .. } => None,
    };
    let Some(target) = target else {
        return;
    };
    let hull = (transform.rotation * Vec3::Y).truncate();
    if hull.angle_to(target).abs() < HEADING_TICK_MIN_ANGLE {
        return;
    }
    let color = if is_local {
        materials.local_ship.color
    } else {
        materials.other_ship.color
    };
    let center = transform.translation.truncate() + target * AIM_TICK_DISTANCE;
    let across = target.perp() * HEADING_TICK_LENGTH / 2.0;
    gizmos.line(
        (center - across).extend(BEAM_Z),
        (center + across).extend(BEAM_Z),
        color.with_alpha(HEADING_TICK_ALPHA),
    );
}

/// How far (m) the charge line reaches from the muzzle, and how faint it is when the
/// charge starts and when it is full.
const CHARGE_LINE_LENGTH: f32 = 30.0;
const CHARGE_LINE_ALPHA: [f32; 2] = [0.06, 0.28];

/// While a charge cannon charges, a faint line along its barrel, growing stronger with the
/// charge: drawn for every ship the view's player sees, so the target can see it coming.
fn draw_charge_lines<const VIEW: usize>(
    mut gizmos: Gizmos<PointerGizmos<VIEW>>,
    tick: Res<SimTick>,
    config: Res<ChargeCannonConfig>,
    sight: LocalSight,
    views: Query<&PlayerView>,
    ships: Query<
        (Entity, &Weapons, &Turret, &Transform, Has<LocalShip>),
        (With<Ship>, Without<ShipInactive>),
    >,
    materials: Res<SolidMaterials>,
) {
    let Some(view) = views.iter().find(|view| view.index == VIEW) else {
        return;
    };
    for (ship, weapons, turret, transform, is_local) in &ships {
        let Weapon::ChargeCannon(ChargeCannon {
            charge: Charge::Charging { since_tick },
            ..
        }) = *weapons.active()
        else {
            continue;
        };
        let clarity = sight.clarity(view, ship);
        if clarity <= 0.0 {
            continue;
        }
        let charge = config.charge(since_tick, tick.0);
        let color = if is_local {
            materials.local_ship.color
        } else {
            materials.other_ship.color
        };
        let alpha = (CHARGE_LINE_ALPHA[0] + (CHARGE_LINE_ALPHA[1] - CHARGE_LINE_ALPHA[0]) * charge)
            * clarity;
        let direction = turret.direction();
        let start = transform.translation.truncate() + direction * config.muzzle_offset;
        let end = start + direction * CHARGE_LINE_LENGTH;
        gizmos.line(
            start.extend(BEAM_Z),
            end.extend(BEAM_Z),
            color.with_alpha(alpha),
        );
    }
}

/// Evac pointer size and its distance from the view's edges (logical px). At the top and
/// the bottom, they keep clear of the HUD's panels.
const POINTER_SHAFT: f32 = 22.0;
/// Each head line runs back this far along and across the shaft: a 90° head.
const POINTER_HEAD_LENGTH: f32 = 9.0;
const POINTER_EDGE_INSET: f32 = 24.0;

/// How an edge pointer is drawn.
#[derive(Clone, Copy)]
enum PointerWeight {
    /// Three hairlines.
    Hairline,
    /// Half again as big, each line three pixels wide: for what must catch the eye.
    Bold,
}

/// Arrows at a view's edge towards what is out of it, laid out in screen space and drawn
/// on the play plane.
struct EdgePointers<'a> {
    camera: &'a Camera,
    camera_transform: &'a GlobalTransform,
    /// The view's rectangle, inset, that the arrows sit on.
    min: Vec2,
    max: Vec2,
    center: Vec2,
}

impl<'a> EdgePointers<'a> {
    fn new(camera: &'a Camera, camera_transform: &'a GlobalTransform) -> Option<Self> {
        let rect = camera.logical_viewport_rect()?;
        Some(Self {
            camera,
            camera_transform,
            min: rect.min + Vec2::new(POINTER_EDGE_INSET, crate::hud::POINTER_TOP_INSET),
            max: rect.max - Vec2::new(POINTER_EDGE_INSET, crate::hud::POINTER_BOTTOM_INSET),
            center: rect.center(),
        })
    }

    /// The point on the plane under `screen`.
    fn to_plane(&self, screen: Vec2) -> Option<Vec3> {
        let ray = self
            .camera
            .viewport_to_world(self.camera_transform, screen)
            .ok()?;
        let distance = (BEAM_Z - ray.origin.z) / ray.direction.z;
        Some(ray.get_point(distance))
    }

    /// Where on the plane the view's centre is.
    fn view_centre(&self) -> Option<Vec2> {
        self.to_plane(self.center).map(|point| point.truncate())
    }

    /// Whether `target` is in the inset view.
    fn in_view(&self, target: Vec2) -> bool {
        self.camera
            .world_to_viewport(self.camera_transform, target.extend(BEAM_Z))
            .is_ok_and(|screen| screen.cmpge(self.min).all() && screen.cmple(self.max).all())
    }

    /// Draws an arrow towards `target` where the line to it from the view's centre leaves
    /// the inset view, if it is out of view.
    fn draw<const VIEW: usize>(
        &self,
        gizmos: &mut Gizmos<PointerGizmos<VIEW>>,
        target: Vec2,
        color: Color,
        weight: PointerWeight,
    ) {
        let Ok(screen) = self
            .camera
            .world_to_viewport(self.camera_transform, target.extend(BEAM_Z))
        else {
            return;
        };
        let (min, max, center) = (self.min, self.max, self.center);
        if screen.cmpge(min).all() && screen.cmple(max).all() {
            return;
        }
        let offset = screen - center;
        let limit = Vec2::select(offset.cmpgt(Vec2::ZERO), max - center, center - min);
        let scale = (limit / offset.abs()).min_element();
        let direction = offset.normalize();
        let (size, strokes): (f32, &[f32]) = match weight {
            PointerWeight::Hairline => (1.0, &[0.0]),
            PointerWeight::Bold => (1.5, &[-1.0, 0.0, 1.0]),
        };
        let tip = center + offset * scale;
        let head_base = tip - direction * POINTER_HEAD_LENGTH * size;
        let tail = head_base - direction * POINTER_SHAFT * size;
        let side = direction.perp() * POINTER_HEAD_LENGTH * size;
        let lines = [
            [tail, tip],
            [head_base - side, tip],
            [head_base + side, tip],
        ];
        for [from, to] in lines {
            // Strokes side by side, a pixel apart across the line.
            let across = (to - from).normalize_or_zero().perp();
            for stroke in strokes {
                let shift = across * *stroke;
                if let (Some(from), Some(to)) =
                    (self.to_plane(from + shift), self.to_plane(to + shift))
                {
                    gizmos.line(from, to, color);
                }
            }
        }
    }
}

/// Arrow at the view's edge towards a transport (ours or someone else's) that is out of
/// view: three hairlines, laid out in screen space and drawn on the play plane.
fn draw_evac_pointers<const VIEW: usize>(
    mut gizmos: Gizmos<PointerGizmos<VIEW>>,
    views: Query<(&PlayerView, &Camera, &GlobalTransform)>,
    active_ships: Query<(), (With<Ship>, Without<ShipInactive>)>,
    transports: Query<(&Transport, &Transform)>,
) {
    let Some((view, camera, camera_transform)) = views.iter().find(|(view, ..)| view.index == VIEW)
    else {
        return;
    };
    if !active_ships.contains(view.ship) {
        return;
    }
    let Some(pointers) = EdgePointers::new(camera, camera_transform) else {
        return;
    };
    let view_centre = pointers.view_centre();
    for (transport, transform) in &transports {
        let target = match transport.state {
            // The nearest point of the lane, which matters more than the beacon at its end.
            TransportState::WarpingIn { lane, .. } => {
                view_centre.map_or(transport.beacon, |point| lane.closest_point(point))
            }
            TransportState::Aborted { .. } => continue,
            TransportState::Waiting { .. }
            | TransportState::Loading { .. }
            | TransportState::Departing { .. }
            | TransportState::Hauling { .. }
            | TransportState::LeavingEmpty { .. } => transform.translation.truncate(),
        };
        pointers.draw(
            &mut gizmos,
            target,
            evac_color(transport.caller == view.ship),
            PointerWeight::Hairline,
        );
    }
}

/// Half the diagonal (m) of the diamond round a tracked ship in view.
const TRACK_MARK_RADIUS: f32 = 2.6;

/// Towards each ship the view's ship tracks (`crate::tracking`): a bold arrow at the view's
/// edge like an evac pointer, in the track's pink, or a diamond round it in view.
fn draw_track_pointers<const VIEW: usize>(
    mut gizmos: Gizmos<PointerGizmos<VIEW>>,
    tick: Res<SimTick>,
    views: Query<(&PlayerView, &Camera, &GlobalTransform)>,
    active_ships: Query<(), (With<Ship>, Without<ShipInactive>)>,
    known_contacts: KnownContacts,
) {
    let Some((view, camera, camera_transform)) = views.iter().find(|(view, ..)| view.index == VIEW)
    else {
        return;
    };
    if !active_ships.contains(view.ship) {
        return;
    }
    let Some(pointers) = EdgePointers::new(camera, camera_transform) else {
        return;
    };
    let color = crate::tracking::TRACK_COLOR;
    for contact in known_contacts.of(view.ship) {
        if !crate::tracking::is_tracked(&contact, tick.0) {
            continue;
        }
        let target = contact.position;
        if pointers.in_view(target) {
            let corners = [Vec2::X, Vec2::Y, Vec2::NEG_X, Vec2::NEG_Y]
                .map(|corner| (target + corner * TRACK_MARK_RADIUS).extend(BEAM_Z));
            gizmos.linestrip(corners.into_iter().chain([corners[0]]), color);
        } else {
            pointers.draw(&mut gizmos, target, color, PointerWeight::Bold);
        }
    }
}

/// Towards where a Guard squad warped in, while the notice shows: a bold arrow at the
/// view's edge in the Guards' accent (`crate::guards`). In view, the flash says it.
fn draw_guard_arrival_pointers<const VIEW: usize>(
    mut gizmos: Gizmos<PointerGizmos<VIEW>>,
    views: Query<(&PlayerView, &Camera, &GlobalTransform)>,
    active_ships: Query<(), (With<Ship>, Without<ShipInactive>)>,
    arrivals: Query<&Transform, With<GuardArrival>>,
) {
    let Some((view, camera, camera_transform)) = views.iter().find(|(view, ..)| view.index == VIEW)
    else {
        return;
    };
    if !active_ships.contains(view.ship) {
        return;
    }
    let Some(pointers) = EdgePointers::new(camera, camera_transform) else {
        return;
    };
    for transform in &arrivals {
        pointers.draw(
            &mut gizmos,
            transform.translation.truncate(),
            crate::guards::GUARD_ACCENT,
            PointerWeight::Bold,
        );
    }
}

/// Towards each extraction zone out of view: a hairline arrow at the view's edge in the
/// zones' colour, brightened so it reads against space.
fn draw_zone_pointers<const VIEW: usize>(
    mut gizmos: Gizmos<PointerGizmos<VIEW>>,
    views: Query<(&PlayerView, &Camera, &GlobalTransform)>,
    active_ships: Query<(), (With<Ship>, Without<ShipInactive>)>,
    zones: Query<&ExtractionZone>,
) {
    let Some((view, camera, camera_transform)) = views.iter().find(|(view, ..)| view.index == VIEW)
    else {
        return;
    };
    if !active_ships.contains(view.ship) {
        return;
    }
    let Some(pointers) = EdgePointers::new(camera, camera_transform) else {
        return;
    };
    let color = Color::from(ZONE_COLOR.to_linear() * 4.0);
    for zone in &zones {
        pointers.draw(&mut gizmos, zone.centre, color, PointerWeight::Hairline);
    }
}

/// Beams of the ships, grapplers and scavengers the view's player sees; an attached one only
/// if they see its target too, so it doesn't give away where something hidden is. Targets
/// that are always visible (rocks, derelicts, transports: not `Observable`) never hide it.
/// They use the interpolated `Transform`s so the line stays glued to the meshes.
fn draw_beams<const VIEW: usize>(
    mut gizmos: Gizmos<SightGizmos<VIEW>>,
    sight: LocalSight,
    views: Query<&PlayerView>,
    time: Res<Time>,
    config: Res<BeamConfig>,
    holders: Query<(Entity, &TractorBeam, &Transform)>,
    targets: Query<&Transform>,
    observables: Query<(), With<Observable>>,
    holds: Query<(&Hold, &Salvage)>,
    hold_config: Res<HoldConfig>,
    inputs: Query<&ShipInput>,
    transports: Query<&Transport>,
    canisters: Query<&Canister>,
    canister_config: Res<CanisterConfig>,
    tick: Res<SimTick>,
    locks: Query<(&ControlledShip, &BeamLock)>,
) {
    let Some(view) = views.iter().find(|view| view.index == VIEW) else {
        return;
    };
    let secs = time.elapsed_secs();
    let locked = |holder: Entity| {
        locks
            .iter()
            .any(|(ship, lock)| ship.0 == holder && *lock == BeamLock::Locked)
    };
    for (holder, beam, holder_tf) in &holders {
        // A beam fades with its holder (and with what it holds, if that can hide).
        let mut fade = sight.clarity(view, holder);
        if fade <= 0.0 {
            continue;
        }
        let from = holder_tf.translation.truncate();
        match *beam {
            TractorBeam::Searching { direction } => {
                // Full strength for the first half of its reach, then fading out smoothly
                // towards the end of it.
                let direction = direction.normalize_or_zero();
                let holder_fade = fade;
                const STEPS: usize = 16;
                let points = (0..=STEPS).map(|step| {
                    let along = step as f32 / STEPS as f32;
                    let fade = 1.0 - ((along - 0.5) / 0.5).clamp(0.0, 1.0);
                    let alpha = 0.12 * fade * fade * (3.0 - 2.0 * fade) * holder_fade;
                    let point = from + direction * config.range * along;
                    (point.extend(BEAM_Z), Color::srgba(0.4, 0.9, 1.0, alpha))
                });
                gizmos.linestrip_gradient(points);
            }
            TractorBeam::Attached {
                target,
                local_anchor,
                tension,
                ..
            } => {
                if observables.contains(target) {
                    fade = fade.min(sight.clarity(view, target));
                    if fade <= 0.0 {
                        continue;
                    }
                }
                let Ok(target_tf) = targets.get(target) else {
                    continue;
                };
                let anchor = target_tf
                    .transform_point(local_anchor.extend(0.0))
                    .truncate();
                // Slack: dim cyan, or amber while the inventory overlay locks it. Taut:
                // bright, shifting to hot white-red near the limit.
                let slack = if locked(holder) {
                    LOCKED_BEAM_COLOR
                } else {
                    Color::srgba(0.3, 0.8, 1.0, 0.35)
                };
                let taut = Color::srgb(1.0, 0.5, 0.4);
                let color = slack.mix(&taut, tension.clamp(0.0, 1.0));
                let color = color.with_alpha(color.alpha() * fade);
                gizmos.circle(
                    Isometry3d::from_translation(anchor.extend(BEAM_Z)),
                    0.25,
                    color,
                );
                let hold = holds.get(holder).ok();
                // The caller's crystals going over to its loading transport (`load_over_tethers`).
                let loading = transports.get(target).is_ok_and(|transport| {
                    transport.caller == holder && transport.state.takes_cargo(tick.0)
                }) && hold.is_some_and(|(hold, _)| !hold.crystals().is_empty());
                // Crystals going between the hold and a canister (`transfer_canisters`).
                let transfer = inputs
                    .get(holder)
                    .ok()
                    .and_then(canister_action)
                    .filter(|(carried, ..)| *carried == CarriedCanister::Towed(target));
                let (filling, emptying) = match (transfer, canisters.get(target), hold) {
                    (Some((_, transfer, kind)), Ok(canister), Some((hold, _))) => match transfer {
                        CanisterTransfer::Fill => (
                            hold.crystals().units_of(kind) > 0
                                && canister.has_room(&canister_config),
                            false,
                        ),
                        CanisterTransfer::Empty => (
                            false,
                            canister.crystals.units_of(kind) > 0
                                && hold.room_for_crystals(&hold_config) > 0,
                        ),
                    },
                    _ => (false, false),
                };
                // Crystals leaving the hold along the beam, or coming into it.
                let unloading = loading || filling;
                // A derelict's hatch opening into the hold (`salvage`).
                let salvaging = hold.is_some_and(|(_, salvage)| {
                    salvage.hatch().is_some_and(|(body, _)| body == target)
                });
                let flow = match (unloading, salvaging || emptying) {
                    (true, _) => Some((from, anchor)),
                    (false, true) => Some((anchor, from)),
                    (false, false) => None,
                };
                match flow {
                    Some((source, sink)) => {
                        draw_flowing_beam(&mut gizmos, source, sink, color, secs)
                    }
                    None => {
                        gizmos.line(from.extend(BEAM_Z), anchor.extend(BEAM_Z), color);
                    }
                }
                if unloading {
                    draw_value_flow(&mut gizmos, from, anchor, secs, fade);
                } else if emptying {
                    draw_value_flow(&mut gizmos, anchor, from, secs, fade);
                }
            }
            TractorBeam::Idle | TractorBeam::Broken => {}
        }
    }
}

/// A slack beam the inventory overlay locks on (`crate::input::BeamLock`).
const LOCKED_BEAM_COLOR: Color = Color::srgba(1.0, 0.72, 0.3, 0.55);

/// An attached tractor beam lights what it passes: this many pools spread along it, slack
/// cyan to taut red like the beam.
const BEAM_LIGHTS: usize = 3;
const BEAM_LIGHT: LightPool = LightPool {
    radius: 2.5,
    brightness: 0.0,
    color: LinearRgba::rgb(0.25, 0.9, 1.3),
};
const BEAM_LIGHT_BRIGHTNESS: f32 = 0.15;
const TAUT_BEAM_LIGHT_COLOR: LinearRgba = LinearRgba::rgb(1.6, 0.5, 0.35);

/// One of the [`BEAM_LIGHTS`] of a tractor beam, the `index`th from its holder; a child of
/// the holder, so it shows only in the views that draw the holder.
#[derive(Component)]
struct BeamLight {
    index: usize,
}

fn add_beam_lights(add: On<Add<TractorBeam>>, mut commands: Commands) {
    commands.entity(add.entity).with_children(|holder| {
        for index in 0..BEAM_LIGHTS {
            holder.spawn((
                Name::new("Tractor beam light"),
                BeamLight { index },
                BEAM_LIGHT,
            ));
        }
    });
}

/// Spreads each attached beam's lights between its holder and its anchor. A target that can
/// hide dims them as faintly as the local views draw it, so the light doesn't point out
/// something hidden (`draw_beams` leaves the beam out for the same reason).
fn light_beams(
    sight: LocalSight,
    views: Query<&PlayerView>,
    holders: Query<(&TractorBeam, &Transform, &Children)>,
    targets: Query<&Transform, Without<BeamLight>>,
    observables: Query<(), With<Observable>>,
    mut lights: Query<(&BeamLight, &mut LightPool, &mut Transform), Without<TractorBeam>>,
) {
    for (beam, holder_tf, children) in &holders {
        let attached = match *beam {
            TractorBeam::Attached {
                target,
                local_anchor,
                tension,
                ..
            } => targets.get(target).ok().map(|target_tf| {
                let anchor = target_tf.transform_point(local_anchor.extend(0.0));
                let clarity = if observables.contains(target) {
                    views
                        .iter()
                        .map(|view| sight.clarity(view, target))
                        .fold(1.0, f32::min)
                } else {
                    1.0
                };
                (anchor, tension.clamp(0.0, 1.0), clarity)
            }),
            TractorBeam::Searching { .. } | TractorBeam::Idle | TractorBeam::Broken => None,
        };
        for &child in children {
            let Ok((light, mut pool, mut transform)) = lights.get_mut(child) else {
                continue;
            };
            let Some((anchor, tension, clarity)) = attached else {
                if pool.brightness != 0.0 {
                    pool.brightness = 0.0;
                }
                continue;
            };
            let along = (light.index as f32 + 0.5) / BEAM_LIGHTS as f32;
            let point = holder_tf.translation.lerp(anchor, along).with_z(BEAM_Z);
            transform.translation = holder_tf.rotation.inverse() * (point - holder_tf.translation);
            *pool = LightPool {
                brightness: BEAM_LIGHT_BRIGHTNESS * (1.0 + tension) * clarity,
                color: BEAM_LIGHT.color.mix(&TAUT_BEAM_LIGHT_COLOR, tension),
                ..BEAM_LIGHT
            };
        }
    }
}

/// Length (m) of one swell of brightness along a beam that something flows through, and
/// how fast (m/s) the swells travel.
const BEAM_FLOW_WAVELENGTH: f32 = 1.6;
const BEAM_FLOW_SPEED: f32 = 4.0;

/// A beam that something flows along, from `source` to `sink`: its brightness swells and
/// dims in a gentle wave travelling that way, so a beam that moves loot reads apart from
/// one that just holds on.
fn draw_flowing_beam<Config: GizmoConfigGroup>(
    gizmos: &mut Gizmos<Config>,
    source: Vec2,
    sink: Vec2,
    color: Color,
    secs: f32,
) {
    let length = source.distance(sink);
    let steps = (length / 0.2).ceil().max(1.0) as usize;
    let alpha = color.alpha();
    let points = (0..=steps).map(|step| {
        let along = step as f32 / steps as f32;
        let distance = length * along;
        let wave = (std::f32::consts::TAU * (distance - secs * BEAM_FLOW_SPEED)
            / BEAM_FLOW_WAVELENGTH)
            .sin();
        let brightness = 0.55 + 0.45 * wave;
        (
            source.lerp(sink, along).extend(BEAM_Z),
            color.with_alpha(alpha * brightness),
        )
    });
    gizmos.linestrip_gradient(points);
}

/// Spacing (m) of the bursts of light that carry value along a beam.
const VALUE_FLOW_SPACING: f32 = 3.0;
/// How fast (m/s) they travel.
const VALUE_FLOW_SPEED: f32 = 9.0;
/// Length (m) of one ripple of the wave they ride on, and its amplitude (m).
const VALUE_FLOW_RIPPLE: f32 = 0.9;
const VALUE_FLOW_AMPLITUDE: f32 = 0.18;

/// Value moving along a beam, from the end that gives it (`source`) to the end that takes
/// it (`sink`): bursts of wavy light travelling that way, which flatten and fade towards
/// both ends. `fade` scales its alpha, as the beam's.
fn draw_value_flow<Config: GizmoConfigGroup>(
    gizmos: &mut Gizmos<Config>,
    source: Vec2,
    sink: Vec2,
    secs: f32,
    fade: f32,
) {
    let offset = sink - source;
    let length = offset.length();
    if length < 0.5 {
        return;
    }
    let (along, across) = (offset / length, offset.perp() / length);
    let travelled = secs * VALUE_FLOW_SPEED;
    let steps = (length / 0.1).ceil() as usize;
    let points = (0..=steps).map(|step| {
        let distance = length * step as f32 / steps as f32;
        // Bright where a burst is, dark between them; both move towards the sink.
        let phase = ((distance - travelled) / VALUE_FLOW_SPACING).rem_euclid(1.0);
        let burst = (1.0 - (phase - 0.5).abs() * 2.0).powi(3);
        let taper = (distance.min(length - distance) / 1.0).clamp(0.0, 1.0);
        let ripple =
            (std::f32::consts::TAU * (distance - travelled * 1.5) / VALUE_FLOW_RIPPLE).sin();
        let point =
            source + along * distance + across * ripple * VALUE_FLOW_AMPLITUDE * burst * taper;
        (
            point.extend(BEAM_Z + 0.01),
            CRYSTAL_COLOR.with_alpha((0.15 + 0.85 * burst * taper) * fade),
        )
    });
    gizmos.linestrip_gradient(points);
}

/// The turret model of the weapon it shows; turned from the sim's [`Turret`] angle.
#[derive(Component)]
pub struct TurretModel(pub WeaponKind);

/// A system rather than an `Add<Ship>` observer: the colour depends on `LocalShip`,
/// which is inserted after the ship is spawned, and the model on `ShipStats`, which the
/// fitting brings.
#[allow(clippy::too_many_arguments)]
fn add_ship_visuals(
    ships: Query<
        (
            Entity,
            &ShipStats,
            Has<LocalShip>,
            Option<&Weapons>,
            Has<GuardShip>,
        ),
        (With<Ship>, Without<Thrusters>),
    >,
    modules: Res<ModuleConfig>,
    materials: Res<SolidMaterials>,
    mut scene_materials: ResMut<Assets<SceneMaterial>>,
    models: Res<Models>,
    (ship_models, guard_models): (Res<ShipModelAssets>, Res<GuardModelAssets>),
    mut meshes: ResMut<Assets<Mesh>>,
    mut commands: Commands,
) {
    for (ship, stats, is_local, weapons, is_guard) in &ships {
        let materials = materials.of_ship(is_local, is_guard);
        let mut hull = commands.entity(ship);
        hull.insert(Thrusters {
            layout: thruster_layout(stats, &modules),
            color: materials.color,
        });
        if is_guard {
            insert_guard_model(
                &mut hull,
                stats,
                &modules,
                &guard_models,
                &mut scene_materials,
                &mut meshes,
            );
        } else {
            insert_ship_model(
                &mut hull,
                stats,
                &modules,
                &ship_models,
                Some(&materials.hull_paint),
                &mut meshes,
            );
        }
        // The barrel glows with the gun's heat, so each ship paints it with its own copy.
        let Some(turret_paint) = scene_materials.get(&materials.turret_paint).cloned() else {
            continue;
        };
        let barrel = Barrel {
            cold_color: turret_paint.base.base_color.to_linear(),
            cold_emissive: turret_paint.base.emissive,
            paint: scene_materials.add(turret_paint),
        };
        // `swap_turret_models` follows the weapon from here on.
        let weapon = weapons.map_or(Loadout::FREE_WEAPON, Weapons::fitted);
        spawn_turret(&mut commands, ship, weapon, barrel, &models);
    }
}

/// A ship's model and nozzles follow its modules: a client first builds the ship from the
/// fitting it requires by default, then again once the replicated one arrives.
fn rebuild_ship_models(
    mut ships: Query<
        (
            Entity,
            &ShipStats,
            Has<LocalShip>,
            &Children,
            &mut Thrusters,
            Has<GuardShip>,
        ),
        (With<Ship>, Changed<ShipStats>),
    >,
    parts: Query<(), With<ShipModelPart>>,
    modules: Res<ModuleConfig>,
    materials: Res<SolidMaterials>,
    mut scene_materials: ResMut<Assets<SceneMaterial>>,
    (ship_models, guard_models): (Res<ShipModelAssets>, Res<GuardModelAssets>),
    mut meshes: ResMut<Assets<Mesh>>,
    mut commands: Commands,
) {
    for (ship, stats, is_local, children, mut thrusters, is_guard) in &mut ships {
        let materials = materials.of_ship(is_local, is_guard);
        for &child in children {
            if parts.contains(child) {
                commands.entity(child).despawn();
            }
        }
        thrusters.layout = thruster_layout(stats, &modules);
        if is_guard {
            insert_guard_model(
                &mut commands.entity(ship),
                stats,
                &modules,
                &guard_models,
                &mut scene_materials,
                &mut meshes,
            );
            continue;
        }
        insert_ship_model(
            &mut commands.entity(ship),
            stats,
            &modules,
            &ship_models,
            Some(&materials.hull_paint),
            &mut meshes,
        );
    }
}

/// The turret model showing a `weapon` on `ship`, its barrel painted with `barrel`.
fn spawn_turret(
    commands: &mut Commands,
    ship: Entity,
    weapon: WeaponKind,
    barrel: Barrel,
    models: &Models,
) {
    let mut turret = commands.spawn((
        Name::new("Turret"),
        TurretModel(weapon),
        ChildOf(ship),
        Transform::from_xyz(0.0, 0.0, SHIP_TURRET_SEAT),
        Visibility::default(),
    ));
    models.insert_visuals(weapon.into(), &mut turret, Some(&barrel.paint));
    turret.insert(barrel);
}

/// Swaps a ship's turret model for the one of the weapon it now has fitted: a spare swapped
/// in, the free loadout's weapon back when the ship is destroyed and drops it. The barrel keeps
/// its paint; its muzzle flashes and heat light go with the old model.
fn swap_turret_models(
    ships: Query<(Entity, &Weapons, &Children), Changed<Weapons>>,
    turrets: Query<(&TurretModel, &Barrel)>,
    models: Res<Models>,
    mut commands: Commands,
) {
    for (ship, weapons, children) in &ships {
        let weapon = weapons.active().kind();
        for &child in children {
            if let Ok((TurretModel(shown), barrel)) = turrets.get(child)
                && *shown != weapon
            {
                commands.entity(child).despawn();
                spawn_turret(&mut commands, ship, weapon, barrel.clone(), &models);
            }
        }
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

/// Draws an asteroid's mesh, and redraws it whenever a chip changes its shape. The sim
/// builds the mesh along with the slices it plays on; a rock it could only make a prism
/// of is drawn as one.
fn add_asteroid_visuals(
    insert: On<Insert<ShadowCaster>>,
    rocks: Query<(&AsteroidShape, Option<&RockMesh>)>,
    materials: Res<SolidMaterials>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let Ok((shape, rock)) = rocks.get(insert.entity) else {
        return;
    };
    let mesh = match rock {
        Some(rock) => asteroid_mesh::render_mesh(rock, &shape.source),
        None => extruded_polygon(&shape.vertices, shape.height),
    };
    commands.entity(insert.entity).insert((
        Mesh3d(meshes.add(mesh)),
        MeshMaterial3d(materials.asteroid.clone()),
    ));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_labels_are_pixel_exact() {
        let pixels: Vec<_> = label_pixels(&grid_label_font(), "E5");
        // A pixel font at its native size covers whole pixels, each once; its capitals
        // and digits are 7 pixels high.
        let height = pixels.iter().map(|&(_, y)| y).max().unwrap() + 1;
        let mut unique = pixels.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), pixels.len());
        assert_eq!(height, 7);
    }

    /// Two local players' views, as split-screen has them, and a rival ship.
    struct SplitScreen {
        app: App,
        ships: [Entity; 2],
        rival: Entity,
    }

    fn split_screen() -> SplitScreen {
        // Each frame a second long, so the drawn clarity eases all the way at once.
        let mut app = App::new();
        app.init_resource::<RevealAll>()
            .add_plugins((
                bevy::time::TimePlugin,
                HierarchyPropagatePlugin::<RenderLayers>::new(PostUpdate),
                HierarchyPropagatePlugin::<MeshTag>::new(PostUpdate),
                crate::glimpse::plugin,
            ))
            .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                std::time::Duration::from_secs(1),
            ))
            .add_systems(
                Update,
                apply_sight.after(crate::glimpse::ease_drawn_clarity),
            );
        let world = app.world_mut();
        let ships = [0, 1].map(|_| {
            world
                .spawn((Observable, Sight::default(), Visibility::default()))
                .id()
        });
        for (index, ship) in ships.into_iter().enumerate() {
            world.spawn(PlayerView { index, ship });
        }
        let rival = world
            .spawn((Observable, Visibility::default()))
            .with_child(Visibility::default())
            .id();
        SplitScreen { app, ships, rival }
    }

    impl SplitScreen {
        fn sees(&mut self, ship: usize, seen: Entity) {
            self.app
                .world_mut()
                .get_mut::<Sight>(self.ships[ship])
                .unwrap()
                .visible
                .push(seen);
        }

        fn layers(&mut self, entity: Entity) -> RenderLayers {
            // The first frame has no time passed.
            self.app.update();
            self.app.update();
            self.app
                .world()
                .get::<RenderLayers>(entity)
                .unwrap()
                .clone()
        }
    }

    fn view_layers(indices: &[usize]) -> RenderLayers {
        indices
            .iter()
            .map(|&index| PlayerView::own_layer(index))
            .collect()
    }

    #[test]
    fn a_ship_seen_by_one_local_player_is_drawn_only_in_their_view() {
        let mut screen = split_screen();
        screen.sees(0, screen.rival);
        let rival = screen.rival;
        assert_eq!(screen.layers(rival), view_layers(&[0]));
        let child = screen.app.world().get::<Children>(rival).unwrap()[0];
        assert_eq!(
            screen.layers(child),
            view_layers(&[0]),
            "children follow their observable"
        );
    }

    #[test]
    fn the_other_local_ship_is_drawn_only_if_your_ship_sees_it() {
        let mut screen = split_screen();
        let [first, second] = screen.ships;
        screen.sees(1, first);
        assert_eq!(screen.layers(first), view_layers(&[0, 1]));
        assert_eq!(screen.layers(second), view_layers(&[1]));
    }

    #[test]
    fn a_glimpsed_ship_is_drawn_faintly_only_in_its_view() {
        let mut screen = split_screen();
        let rival = screen.rival;
        screen
            .app
            .world_mut()
            .get_mut::<Sight>(screen.ships[1])
            .unwrap()
            .glimpsed
            .push(Glimpse {
                entity: rival,
                clarity: 0.4,
            });
        assert_eq!(screen.layers(rival), view_layers(&[1]));
        let tag = screen.app.world().get::<MeshTag>(rival);
        assert_eq!(crate::glimpse::tag_clarity(tag, 0), 0.0);
        assert!((crate::glimpse::tag_clarity(tag, 1) - 0.4).abs() < 0.01);
    }

    #[test]
    fn a_ship_nobody_sees_is_drawn_in_no_view_until_revealed() {
        let mut screen = split_screen();
        let rival = screen.rival;
        assert_eq!(screen.layers(rival), RenderLayers::none());
        screen.app.world_mut().resource_mut::<RevealAll>().0 = true;
        assert_eq!(screen.layers(rival), view_layers(&[0, 1]));
    }
}
