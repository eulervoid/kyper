//! Minimal visuals: extruded polygons for ships and asteroids, a starfield far below,
//! a faint dust sheet that shows the light and the asteroids' shadows, and a faint
//! grid so motion is readable.
//!
//! Lighting traces the simulation's light model (`crate::lighting`), so the shadows drawn
//! are the shadows that hide ships. Ships, canisters, mines, seekers, sentries, grapplers,
//! scavengers and nests are drawn only in the views whose player sees or glimpses them, as
//! faintly as they are glimpsed (`crate::glimpse`).

use avian2d::prelude::{Position, SpatialQuery, SpatialQueryFilter};
use bevy::{
    app::{HierarchyPropagatePlugin, Propagate, PropagateSet},
    asset::RenderAssetUsages,
    camera::visibility::{RenderLayers, VisibilitySystems},
    ecs::system::SystemParam,
    mesh::{Indices, MeshTag, PrimitiveTopology},
    platform::collections::HashMap,
    prelude::*,
};
use kyper_net::contacts::KnownContacts;
use kyper_sim::light::blocked_by_cross_section;
use kyper_sim::{
    TICK_HZ,
    arena::{ArenaConfig, ArenaPart},
    canister::canister_action,
    fitting::Module,
    prelude::*,
};

/// Greyish teal metal.
const BRACK_COLOR: Color = Color::srgb(0.49, 0.66, 0.64);
/// Almost white, with a hint of warm amber.
const HALCENE_COLOR: Color = Color::srgb(0.96, 0.9, 0.79);
/// Dark grey metal with a hint of violet; as light as it takes to read on the HUD.
const MORVANE_COLOR: Color = Color::srgb(0.47, 0.44, 0.55);
/// Brack, denser and brighter.
const PRESSED_COLOR: Color = Color::srgb(0.63, 0.82, 0.79);
/// Between Brack and Halcene, which it is made of.
const FUSED_COLOR: Color = Color::srgb(0.78, 0.83, 0.72);

/// Substances in general, holds and mining rigs: the most common one's.
pub const SUBSTANCE_COLOR: Color = BRACK_COLOR;
pub const MINING_RIG_COLOR: Color = SUBSTANCE_COLOR;
pub const CANISTER_DEPOT_COLOR: Color = SUBSTANCE_COLOR;
/// The green of a collector's light: the drone, its marker and its pickup.
pub const COLLECTOR_DRONE_COLOR: Color = Color::srgb(0.45, 1.0, 0.7);
/// The colour of what it makes.
pub const SYNTHESIZER_COLOR: Color = FUSED_COLOR;
/// The colour of what it presses.
pub const COMPRESSING_RIG_COLOR: Color = PRESSED_COLOR;
/// The blue of a peaceful sentry's searchlight.
pub const SENTRY_KIT_COLOR: Color = Color::srgb(0.4, 0.75, 1.0);

/// The violet blue of torn space (`crate::warp`).
pub const WARP_BEACON_COLOR: Color = Color::srgb(0.5, 0.52, 1.0);

/// A substance's own colour, on the HUD, in lists and on arrows. Its class ([`Thing::rarity`])
/// only colours its name and frame.
pub fn substance_color(kind: SubstanceKind) -> Color {
    match kind {
        SubstanceKind::Brack => BRACK_COLOR,
        SubstanceKind::Halcene => HALCENE_COLOR,
        SubstanceKind::Morvane => MORVANE_COLOR,
        SubstanceKind::Pressed => PRESSED_COLOR,
        SubstanceKind::Fused => FUSED_COLOR,
    }
}

/// Ethrine's own colour, likewise: a dusty coral.
pub const ETHRINE_COLOR: Color = Color::srgb(0.88, 0.58, 0.5);

/// The colour of lamps and lights that tell of a substance: its own, but as bright for a dark
/// one as for the others.
pub fn substance_light(kind: SubstanceKind) -> LinearRgba {
    let color = substance_color(kind).to_linear();
    let brightest = color.red.max(color.green).max(color.blue);
    (color * (0.8 / brightest)).with_alpha(1.0)
}
pub const SHIELD_CHARGE_COLOR: Color = Color::srgb(0.45, 0.8, 1.0);
pub const REPAIR_KIT_COLOR: Color = Color::srgb(1.0, 0.6, 0.25);
/// Rocket orange: rockets, their exhaust and their pickups.
pub const ROCKET_COLOR: Color = Color::srgb(1.0, 0.5, 0.25);
/// Signal pink: probes, their pickups and their scan rings.
pub const PROBE_COLOR: Color = Color::srgb(1.0, 0.45, 0.75);
/// The field's mines, their lights.
const FIELD_MINE_COLOR: Color = Color::srgb(1.0, 0.22, 0.3);
/// Mines ships carry and drop: their pickups and lights. Blue, as far from the field's red
/// as the substances' colours leave room for.
pub const DROPPED_MINE_COLOR: Color = Color::srgb(0.25, 0.45, 1.0);
/// Electric cyan: EMP rockets and mines, their pulses and the arcs over the ships they hit.
pub const EMP_COLOR: Color = Color::srgb(0.3, 0.95, 1.0);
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
/// Pale electric blue: the ion cannon, its pickup and its shots, and the engines they slow.
pub const ION_CANNON_COLOR: Color = Color::srgb(0.5, 0.68, 1.0);
/// Pale steel: a module found as gear, its pickup and its mote on the salvage beam.
pub const MODULE_COLOR: Color = Color::srgb(0.85, 0.9, 1.0);
pub const SCRAP_COLOR: Color = Color::srgb(0.85, 0.62, 0.45);
pub const ELECTRONICS_COLOR: Color = Color::srgb(0.45, 0.9, 0.45);
pub const DRONE_CORE_COLOR: Color = Color::srgb(1.0, 0.4, 0.3);

pub const BEAM_Z: f32 = 0.4;
/// Height of the reference grid, just below the ships.
pub(crate) const GRID_Z: f32 = -0.3;
/// Height of the dust sheet, just below the grid.
const DUST_Z: f32 = -0.35;

use crate::{
    GameState, LocalShip,
    camera::{MAX_VIEWS, PlayerView, farthest_seen},
    glimpse::{DrawnClarity, shines_by_itself},
    guards::{GuardModelAssets, insert_guard_model},
    gun::Barrel,
    icons::accent_color,
    input::{BeamLock, ControlledShip},
    lighting::{
        Finish, GlowMaterial, LightPool, MediaGrid, ModelTexture, NebulaMaterial, OcclusionLooks,
        SceneBuffers, SceneMaterial, SightFog, additive_glow, model_scene_material, scene_material,
    },
    livery,
    models::{Model, ModelLamp, Models, SENTRY_HEAD_SEAT, SHIP_TURRET_SEAT},
    ship_model::{
        ShipFinish, ShipModelAssets, ShipModelPart, insert_module_pickup, insert_ship_model,
        thruster_layout,
    },
    thruster::{Thruster, Thrusters},
};

use crate::asteroid_mesh;
use crate::inventory_overlay::BeamedStores;
use crate::prospecting::KnownDeposits;
use crate::screen_marks::{ScreenMarkGizmos, ViewScreen, ViewScreens};
use crate::substances::RockSurfaces;

pub fn plugin(app: &mut App) {
    app.insert_resource(ClearColor(Color::srgb(0.0, 0.0, 0.0)))
        .init_resource::<RevealAll>()
        .init_resource::<SolidMaterials>()
        .init_resource::<SolidMeshes>()
        .init_gizmo_group::<PlaneMarkGizmos<0>>()
        .init_gizmo_group::<PlaneMarkGizmos<1>>()
        .init_gizmo_group::<SightGizmos<0>>()
        .init_gizmo_group::<SightGizmos<1>>()
        // From its spawn: observers give it lights and drill parts before `add_ship_visuals`
        // gives it a model, and children that can be seen need a parent that can.
        .register_required_components::<Ship, Visibility>()
        // `apply_sight` puts each observable on the layers of the views that draw it, with
        // how faintly each draws it, and its children (turret, hatch, lamps) follow,
        // but for what shines by itself (`glimpse::shines_by_itself`).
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
        .add_systems(Update, hide_stowed_pickups)
        .add_observer(add_mine_visuals)
        .add_observer(add_mine_light)
        .add_observer(add_seeker_visuals)
        .add_observer(add_probe_visuals)
        .add_observer(add_flare_visuals)
        .add_observer(add_decoy_visuals)
        .add_observer(add_sentry_visuals)
        .add_observer(add_grappler_visuals)
        .add_observer(add_tug_visuals)
        .add_observer(add_nest_visuals)
        .add_observer(add_transport_visuals)
        .add_observer(add_beam_lights)
        .add_systems(Update, apply_starlit_dust)
        .add_systems(OnEnter(GameState::BaseStation), hide_grid)
        .add_systems(OnExit(GameState::BaseStation), show_grid)
        .add_systems(
            Startup,
            (
                spawn_dust,
                spawn_nebula,
                spawn_grid,
                create_projectile_assets,
                create_pickup_assets,
                configure_plane_mark_gizmos,
                configure_sight_gizmos,
            ),
        )
        .add_systems(
            Update,
            (
                draw_arena_edge.run_if(not(in_state(GameState::BaseStation))),
                (
                    add_ship_visuals,
                    rebuild_ship_models,
                    swap_turret_models,
                    orient_turrets,
                )
                    .chain(),
                toggle_reveal_all,
                apply_sight.after(crate::glimpse::ease_drawn_clarity),
                (draw_beams::<0>, draw_beams::<1>),
                light_beams,
                blink_mines,
                point_seeker_flames,
                aim_sentries,
                fill_nests,
                draw_transports,
            ),
        )
        .add_systems(
            Update,
            (
                draw_probe_scans::<0>,
                draw_probe_scans::<1>,
                draw_own_decoys::<0>,
                draw_own_decoys::<1>,
                draw_zone_rims::<0>,
                draw_zone_rims::<1>,
                keep_hairlines_a_logical_pixel::<0>,
                keep_hairlines_a_logical_pixel::<1>,
            ),
        )
        .add_systems(Update, flicker_flares)
        // Once everything is where it will be drawn, so that the marks on the screen stay with
        // what they mark as the camera follows its ship.
        .add_systems(
            PostUpdate,
            (
                draw_aim_ticks,
                draw_heading_ticks,
                draw_charge_lines,
                draw_warp_lanes,
                draw_evac_pointers,
                draw_track_pointers,
                draw_guard_arrival_pointers,
                draw_zone_pointers,
                (draw_motherlode_pointers, draw_prospecting_pointers),
            )
                .after(TransformSystems::Propagate),
        );
}

/// Shared materials of the solid meshes.
#[derive(Resource)]
struct SolidMaterials {
    field_mine: MineMaterials,
    dropped_mine: MineMaterials,
    emp_mine: MineMaterials,
    flare_glow: Handle<SceneMaterial>,
    seeker_flame: Handle<SceneMaterial>,
    probe_light: Handle<SceneMaterial>,
    flare: Handle<SceneMaterial>,
    decoy_light: Handle<SceneMaterial>,
    grappler_lens: Handle<SceneMaterial>,
    scavenger_lens: Handle<SceneMaterial>,
    collector_lens: Handle<SceneMaterial>,
    nest_store: Handle<SceneMaterial>,
    liveries: HashMap<ShipColor, ShipMaterials>,
    /// A GuardShip's turret: dark, the barrel in the Guards' accent.
    guard_ship: ShipMaterials,
}

/// The marks and the engine flames of the local players' own ships, and of all others. They tell
/// whose ship it is whatever it is painted in, so they never take its [`ShipColor`].
const OWN_MARK_COLOR: Color = Color::srgb(0.3, 0.8, 1.0);
const OTHERS_MARK_COLOR: Color = Color::srgb(1.0, 0.4, 0.3);

fn mark_color(is_local: bool) -> Color {
    match is_local {
        true => OWN_MARK_COLOR,
        false => OTHERS_MARK_COLOR,
    }
}

/// The hull modules adrift on the field, which are nobody's yet: their paint, their bracket and
/// their callout.
pub(crate) const LOOSE_MODULE_COLOR: Color = Color::srgb(0.3, 0.8, 1.0);

/// What a mine's blinking light is drawn with.
struct MineMaterials {
    light: Handle<SceneMaterial>,
    glow: Handle<SceneMaterial>,
}

struct ShipMaterials {
    /// The models' team paint (see `models`): the hull's livery and the turret's barrel.
    hull_paint: Handle<SceneMaterial>,
    turret_paint: Handle<SceneMaterial>,
}

/// Shared meshes of the small things' lamps, lenses, glows and flames, so equal ones are drawn
/// as instances. Their bodies are `Models`.
#[derive(Resource)]
struct SolidMeshes {
    mine_light: Handle<Mesh>,
    mine_glow: Handle<Mesh>,
    grappler_lens: Handle<Mesh>,
    tug_lens: Handle<Mesh>,
    nest_store: Handle<Mesh>,
    probe_lamp: Handle<Mesh>,
    flare: Handle<Mesh>,
    flare_glow: Handle<Mesh>,
    decoy_lamp: Handle<Mesh>,
    seeker_flame: Handle<Mesh>,
}

impl FromWorld for SolidMeshes {
    fn from_world(world: &mut World) -> Self {
        let mine_radius = world.resource::<MineConfig>().radius;
        let grappler_radius = world.resource::<GrapplerConfig>().radius;
        let tug_radius = world.resource::<TugConfig>().radius;
        let nest_radius = world.resource::<ScavengerConfig>().nest_radius;
        let probe_radius = world.resource::<ProbeConfig>().radius;
        let flare_radius = world.resource::<FlareConfig>().radius;
        let decoy_radius = world.resource::<DecoyConfig>().radius;
        let seeker_radius = world.resource::<SeekerConfig>().radius;
        let mut meshes = world.resource_mut::<Assets<Mesh>>();
        let mut ball = |radius: f32, subdivisions: u32| {
            meshes.add(Sphere::new(radius).mesh().ico(subdivisions).unwrap())
        };
        Self {
            mine_light: ball(mine_radius * 0.5, 3),
            grappler_lens: ball(grappler_radius * 0.26, 3),
            tug_lens: ball(tug_radius * 0.25, 3),
            nest_store: ball(nest_radius * 0.45, 1),
            probe_lamp: ball(probe_radius * 0.38, 3),
            flare: ball(flare_radius, 1),
            decoy_lamp: ball(decoy_radius * 0.32, 3),
            mine_glow: meshes.add(glow_disc(MINE_GLOW_RADIUS)),
            flare_glow: meshes.add(glow_disc(FLARE_GLOW_RADIUS)),
            seeker_flame: meshes.add(Cone {
                radius: seeker_radius * 0.75,
                height: seeker_radius * SEEKER_FLAME_LENGTH,
            }),
        }
    }
}

impl SolidMaterials {
    fn of_ship(&self, color: ShipColor, is_guard: bool) -> &ShipMaterials {
        match is_guard {
            true => &self.guard_ship,
            false => &self.liveries[&color],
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
        let model_texture = world.resource::<ModelTexture>().clone();
        // Paint on the CAD models.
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
            world
                .resource_mut::<Assets<SceneMaterial>>()
                .add(model_scene_material(
                    &scene_buffers,
                    base,
                    &model_texture,
                    sight_fog,
                ))
        };
        let ship = |world: &mut World, color: Color| {
            let turret_color = color.mix(&Color::WHITE, 0.45);
            ShipMaterials {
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
        let mine = |world: &mut World, color: Color| MineMaterials {
            light: scene(
                world,
                StandardMaterial {
                    base_color: (color.to_linear() * 9.0).into(),
                    unlit: true,
                    ..default()
                },
                SightFog::Fogged,
            ),
            glow: scene(
                world,
                additive_glow(color.to_linear() * MINE_GLOW_BRIGHTNESS),
                SightFog::Fogged,
            ),
        };
        Self {
            field_mine: mine(world, FIELD_MINE_COLOR),
            dropped_mine: mine(world, DROPPED_MINE_COLOR),
            emp_mine: mine(world, EMP_COLOR),
            flare_glow: scene(
                world,
                additive_glow(LinearRgba::from(FLARE_COLOR) * FLARE_GLOW_BRIGHTNESS),
                SightFog::Unfogged,
            ),
            seeker_flame: scene(
                world,
                StandardMaterial {
                    base_color: Color::WHITE,
                    emissive: LinearRgba::rgb(10.0, 3.0, 0.4),
                    unlit: true,
                    ..default()
                },
                SightFog::Covered,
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
            collector_lens: scene(
                world,
                StandardMaterial {
                    base_color: Color::WHITE,
                    emissive: LinearRgba::rgb(1.5, 9.0, 4.5),
                    unlit: true,
                    ..default()
                },
                SightFog::Fogged,
            ),
            nest_store: scene(
                world,
                StandardMaterial {
                    base_color: SUBSTANCE_COLOR,
                    emissive: LinearRgba::rgb(0.6, 2.0, 1.4),
                    ..default()
                },
                SightFog::Fogged,
            ),
            liveries: ShipColor::ALL
                .into_iter()
                .map(|color| (color, ship(world, livery::paint(color))))
                .collect(),
            guard_ship: ShipMaterials {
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

/// How many times as strongly the dust (sheet and motes alike, so the motes keep standing out
/// against it) takes the lamps' light as a surface: at the end
/// of a headlight's range the sheet shows about as bright as starlit dust, and closer to the ship
/// it drowns out the edges of the star's shadows.
pub(crate) const DUST_LAMP_GAIN: f32 = 3.0;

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
        Mesh3d(meshes.add(Rectangle::from_size(2.0 * farthest_seen(&arena, DUST_Z)))),
        MeshMaterial3d(
            materials.add(
                GlowMaterial::new(
                    &grid,
                    &scene_buffers,
                    Color::BLACK,
                    DUST_STARLIT,
                    Color::srgb(0.057, 0.063, 0.074),
                )
                .with_lamp_gain(DUST_LAMP_GAIN)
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

/// The grid's lines, a little either side of each cell's edge.
const GRID_LINE_HALF_WIDTH: f32 = 0.06;

/// The mesh of the grid's lines.
#[derive(Component)]
struct ArenaGrid;

/// The base station isn't in the arena.
fn hide_grid(mut grid: Single<&mut Visibility, With<ArenaGrid>>) {
    **grid = Visibility::Hidden;
}

fn show_grid(mut grid: Single<&mut Visibility, With<ArenaGrid>>) {
    **grid = Visibility::Inherited;
}

/// Very faint coordinate grid over the arena (`GridCell`), so motion is readable and
/// places can be named (the cells' names are the HUD's, `hud::plane_labels`). Additive meshes, a little brighter where lit; they never occlude the
/// dust or stars. They cover the whole arena, so every view sees them.
fn spawn_grid(
    mut commands: Commands,
    arena: Res<ArenaConfig>,
    grid: Res<MediaGrid>,
    scene_buffers: Res<SceneBuffers>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<GlowMaterial>>,
) {
    // Between two cells once: each cell's west and south sides, and what is left of the edge.
    let cell_sides = arena.cells(ArenaPart::Whole).flat_map(|cell| {
        let Rect { min, max } = cell.area();
        [
            (min, Vec2::new(max.x, min.y)),
            (min, Vec2::new(min.x, max.y)),
        ]
    });
    let edge = arena
        .edge()
        .into_iter()
        .filter(|side| side.outward == Dir2::X || side.outward == Dir2::Y)
        .map(|side| (side.from, side.to));
    let rects: Vec<Rect> = cell_sides
        .chain(edge)
        .map(|(from, to)| {
            let across = (to - from).normalize().perp() * GRID_LINE_HALF_WIDTH;
            Rect::from_corners(from - across, to + across)
        })
        .collect();
    let color = Color::srgb(0.012, 0.016, 0.024);
    commands.spawn((
        Name::new("Grid lines"),
        ArenaGrid,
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

/// A mesh of rectangles in the plane, facing up.
fn flat_mesh(rects: &[Rect]) -> Mesh {
    quads_mesh(rects.iter().map(|rect| rect_corners(*rect)))
}

/// A rectangle's corners, counter-clockwise from its minimum.
pub(crate) fn rect_corners(rect: Rect) -> [Vec2; 4] {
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

/// An extraction zone's rim: dashes this long (m), with gaps as long, this far (m) inside
/// its cell's edges, so it reads apart from the grid's lines.
const ZONE_RIM_DASH: f32 = 1.25;
const ZONE_RIM_INSET: f32 = 1.5;
/// Like the evac colour, but quieter: it is always there. Clear against space and lit rocks
/// alike.
pub const ZONE_COLOR: Color = Color::srgb(0.88, 0.5, 0.16);

/// Faint coloured noise far behind everything: a hint of nebula.
fn spawn_nebula(
    mut commands: Commands,
    arena: Res<ArenaConfig>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<NebulaMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
    /// Behind the deepest stars (`starfield::DEPTH`).
    const HEIGHT: f32 = -900.0;
    const TEXEL_SIZE: f32 = 9.375;
    /// Side (m) of the noise's coarsest cells.
    const NOISE_CELL: f32 = 600.0;
    let texels = (2.0 * farthest_seen(&arena, HEIGHT) / TEXEL_SIZE)
        .ceil()
        .as_uvec2();
    // Two independent fBm fields blend between a few dim colours.
    let deep_blue = Vec3::new(0.05, 0.08, 0.22);
    let violet = Vec3::new(0.18, 0.06, 0.22);
    let teal = Vec3::new(0.03, 0.16, 0.17);
    let mut data = Vec::with_capacity((texels.element_product() * 4) as usize);
    for y in 0..texels.y {
        for x in 0..texels.x {
            let from_centre = (UVec2::new(x, y).as_vec2() - texels.as_vec2() / 2.0) * TEXEL_SIZE;
            // The offset only picks a part of the noise.
            let p = from_centre / NOISE_CELL + 2.0;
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
            width: texels.x,
            height: texels.y,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    commands.spawn((
        Name::new("Nebula"),
        Mesh3d(meshes.add(Rectangle::from_size(texels.as_vec2() * TEXEL_SIZE))),
        MeshMaterial3d(materials.add(NebulaMaterial {
            base: StandardMaterial {
                base_color_texture: Some(images.add(image)),
                unlit: true,
                ..default()
            },
            extension: default(),
        })),
        Transform::from_xyz(0.0, 0.0, HEIGHT),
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

/// Which views' ships have line of sight to a spot, for effects of what isn't an observable
/// itself.
#[derive(SystemParam)]
pub struct SpotSight<'w, 's> {
    sight: LocalSight<'w, 's>,
    ships: Query<'w, 's, &'static Position, With<Ship>>,
    spatial: SpatialQuery<'w, 's>,
    sections: Query<'w, 's, (), With<CrossSection>>,
}

impl SpotSight<'_, '_> {
    /// The render layers of the views that see the middle or a side of something `radius` (m)
    /// big round `at`, as something right in front may hide the middle. `body`, if it is one
    /// that blocks sight, doesn't hide itself.
    pub fn layers_seeing(&self, at: Vec2, radius: f32, body: Option<Entity>) -> RenderLayers {
        self.sight.layers_where(|view| {
            self.ships.get(view.ship).is_ok_and(|ship| {
                let side = (at - ship.0).normalize_or_zero().perp() * radius;
                let filter = SpatialQueryFilter::from_excluded_entities(
                    std::iter::once(view.ship).chain(body),
                );
                [Vec2::ZERO, side, -side].into_iter().any(|offset| {
                    !blocked_by_cross_section(
                        &self.spatial,
                        &self.sections,
                        ship.0,
                        at + offset,
                        &filter,
                    )
                })
            })
        })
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
/// ships in every view, but for those in the arms of a transport, which everyone sees with it.
fn apply_sight(
    sight: LocalSight,
    mut observables: Query<
        (
            Entity,
            &mut Visibility,
            Option<&mut Propagate<RenderLayers>>,
            Option<&mut Propagate<MeshTag>>,
            Option<&DrawnClarity>,
            Option<&ShipInactive>,
        ),
        With<Observable>,
    >,
    mut commands: Commands,
) {
    for (entity, mut visibility, layers, tag, drawn, inactive) in &mut observables {
        let in_arms = match inactive {
            Some(ShipInactive::Aboard) => true,
            Some(ShipInactive::Destroyed { .. } | ShipInactive::Extracted { .. }) | None => false,
        };
        visibility.set_if_neq(if inactive.is_some() && !in_arms {
            Visibility::Hidden
        } else {
            Visibility::Inherited
        });
        let drawing = Propagate(sight.layers_where(|view| in_arms || sight.draws(view, entity)));
        match layers {
            Some(mut layers) => {
                layers.set_if_neq(drawing);
            }
            None => {
                commands.entity(entity).insert(drawing);
            }
        }
        let clarity = if in_arms {
            DrawnClarity([1.0; MAX_VIEWS])
        } else {
            drawn.copied().unwrap_or_default()
        };
        let faintness = Propagate(clarity.mesh_tag());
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

/// Bolts are yellow; a charge cannon's shot is violet, and bigger the more it charged; an ion
/// cannon's is a pale blue ball.
#[derive(Resource)]
struct ProjectileAssets {
    mesh: Handle<Mesh>,
    bolt: Handle<SceneMaterial>,
    charged: Handle<SceneMaterial>,
    shell_mesh: Handle<Mesh>,
    shell: Handle<SceneMaterial>,
    ion_mesh: Handle<Mesh>,
    ion: Handle<SceneMaterial>,
    exhaust_mesh: Handle<Mesh>,
    rocket: Handle<SceneMaterial>,
    emp_rocket: Handle<SceneMaterial>,
}

fn create_projectile_assets(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<SceneMaterial>>,
    scene_buffers: Res<SceneBuffers>,
) {
    let mut glowing = |base: StandardMaterial| {
        materials.add(scene_material(&scene_buffers, base, SightFog::Covered))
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
        ion_mesh: meshes.add(Sphere::new(0.24)),
        ion: glowing(StandardMaterial {
            base_color: ION_CANNON_COLOR,
            emissive: LinearRgba::rgb(3.0, 6.0, 16.0),
            unlit: true,
            ..default()
        }),
        // The rocket's white-hot exhaust, behind its body (`Model::Rocket`).
        exhaust_mesh: meshes.add(Cone::new(0.11, 0.9)),
        rocket: glowing(StandardMaterial {
            base_color: ROCKET_COLOR,
            emissive: LinearRgba::rgb(9.0, 3.6, 1.0),
            unlit: true,
            ..default()
        }),
        emp_rocket: glowing(StandardMaterial {
            base_color: EMP_COLOR,
            emissive: LinearRgba::rgb(1.0, 6.0, 9.0),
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
const EMP_ROCKET_LIGHT: LightPool = LightPool {
    color: LinearRgba::rgb(0.3, 1.4, 1.8),
    ..ROCKET_LIGHT
};
/// A shell lights up a wider patch, in its yellow-green, so it is seen coming.
const SHELL_LIGHT: LightPool = LightPool {
    radius: 4.0,
    brightness: 1.2,
    color: LinearRgba::rgb(1.2, 1.6, 0.35),
};
const ION_LIGHT: LightPool = LightPool {
    radius: 4.0,
    brightness: 1.5,
    color: LinearRgba::rgb(0.5, 0.9, 2.0),
};

fn add_projectile_visuals(
    add: On<Add<Projectile>>,
    assets: Option<Res<ProjectileAssets>>,
    models: Res<Models>,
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
        ProjectileKind::Ion => (&assets.ion_mesh, assets.ion.clone(), ION_LIGHT, 1.0),
        ProjectileKind::Rocket | ProjectileKind::EmpRocket => {
            let (accent, light) = if projectile.kind == ProjectileKind::EmpRocket {
                (&assets.emp_rocket, EMP_ROCKET_LIGHT)
            } else {
                (&assets.rocket, ROCKET_LIGHT)
            };
            let mut rocket = commands.entity(add.entity);
            models.insert_visuals(Model::Rocket, &mut rocket, Some(accent));
            rocket.insert(light).with_child((
                Mesh3d(assets.exhaust_mesh.clone()),
                MeshMaterial3d(accent.clone()),
                // The cone tapers towards +Y; the exhaust towards the back.
                Transform::from_xyz(0.0, -0.85, 0.0)
                    .with_rotation(Quat::from_rotation_z(std::f32::consts::PI)),
            ));
            return;
        }
    };
    commands.entity(add.entity).insert((
        Mesh3d(mesh.clone()),
        MeshMaterial3d(material),
        light,
        transform.with_scale(Vec3::new(scale, 1.0 + 0.5 * (scale - 1.0), scale)),
    ));
}

/// What every pickup hangs in (`Model::PickupBracket`) and its accent, both lit in the
/// colour of its icon. Substance pickups are chunks of their own look (`crate::substances`).
#[derive(Resource)]
struct PickupAssets {
    accents: Vec<(Thing, Handle<SceneMaterial>)>,
}

/// How bright a pickup's bracket glows, in multiples of its colour: seen from afar, short
/// of washing out to white.
const PICKUP_GLOW: f32 = 2.2;
/// The longest side (m) of what hangs in a pickup's bracket, and of a module, which hangs in
/// a bigger one so its parts still read.
const PICKUP_LENGTH: f32 = 0.7;
const MODULE_PICKUP_LENGTH: f32 = 1.0;

fn create_pickup_assets(
    mut commands: Commands,
    mut materials: ResMut<Assets<SceneMaterial>>,
    scene_buffers: Res<SceneBuffers>,
) {
    let things = ItemKind::ALL
        .into_iter()
        .map(Thing::Item)
        .chain(WeaponKind::ALL.map(Thing::Weapon))
        .chain(Module::ALL.map(Thing::Module))
        .chain(Valuable::ALL.map(Thing::Valuable))
        .chain(MaterialKind::BY_WORTH.map(Thing::Material));
    let accents = things
        .map(|thing| {
            let color = accent_color(thing, LOOSE_MODULE_COLOR);
            let base = StandardMaterial {
                base_color: color,
                emissive: color.to_linear() * PICKUP_GLOW,
                ..default()
            };
            let material = scene_material(&scene_buffers, base, SightFog::Fogged);
            (thing, materials.add(material))
        })
        .collect();
    commands.insert_resource(PickupAssets { accents });
}

/// The model that shows an item, and how long (m) its longest side is built.
fn item_model(kind: ItemKind) -> (Model, f32) {
    match kind {
        ItemKind::ShieldCharge => (Model::ShieldCharge, 0.45),
        ItemKind::RepairKit => (Model::RepairKit, 0.44),
        ItemKind::BasicProbe => (Model::BasicProbe, 0.75),
        ItemKind::DroneProbe => (Model::DroneProbe, 0.65),
        ItemKind::Prospector => (Model::Prospector, 0.88),
        ItemKind::CollectorDrone => (Model::Collector, 1.0),
        ItemKind::Rocket | ItemKind::EmpRocket => (Model::Rocket, 0.88),
        ItemKind::Mine | ItemKind::EmpMine => (Model::Mine, 0.7),
        ItemKind::Flare => (Model::Flare, 0.6),
        ItemKind::Smoke => (Model::Smoke, 0.5),
        ItemKind::Decoy => (Model::Decoy, 0.7),
        ItemKind::MiningRig => (Model::RigBase, 2.4),
        ItemKind::CompressingRig => (Model::CompressingRigBase, 2.8),
        ItemKind::CanisterDepot => (Model::Depot, 5.2),
        ItemKind::Synthesizer => (Model::Synthesizer, 6.0),
        ItemKind::SentryKit => (Model::SentryBase, 1.2),
        ItemKind::WarpBeacon => (Model::WarpBeacon, 0.58),
    }
}

/// The model that shows a valuable, and how long (m) its longest side is built.
fn valuable_model(kind: Valuable) -> (Model, f32) {
    match kind {
        Valuable::Relic => (Model::Relic, 0.6),
        Valuable::DataCore(_) => (Model::DataCore, 0.5),
    }
}

/// The model that shows a material, and how long (m) its longest side is built.
fn material_model(kind: MaterialKind) -> (Model, f32) {
    match kind {
        MaterialKind::Scrap => (Model::Scrap, 0.55),
        MaterialKind::Electronics => (Model::Electronics, 0.46),
        MaterialKind::DroneCore => (Model::DroneCore, 0.51),
    }
}

/// How far (m) a weapon's turret model reaches in front of its mount
/// (`tools/cad/kyper_cad/turrets.py`), and behind it.
fn turret_reach(kind: WeaponKind) -> f32 {
    match kind {
        WeaponKind::MiningLaser => 1.6,
        WeaponKind::Cannon => 1.29,
        WeaponKind::ChargeCannon => 1.8,
        WeaponKind::GrenadeLauncher => 1.05,
        WeaponKind::IonCannon => 1.5,
    }
}
const TURRET_BACK: f32 = 0.33;

/// A pickup: the thing itself, small, in a bracket glowing in its colour.
fn add_pickup_visuals(
    add: On<Add<Pickup>>,
    assets: Option<Res<PickupAssets>>,
    models: Res<Models>,
    ship_models: Res<ShipModelAssets>,
    modules: Res<ModuleConfig>,
    pickups: Query<&Pickup>,
    mut commands: Commands,
) {
    let (Some(assets), Ok(pickup)) = (assets, pickups.get(add.entity)) else {
        return;
    };
    // A damaged part looks like a whole one; its callout tells.
    let thing = pickup.thing().whole();
    let Some((_, accent)) = assets.accents.iter().find(|(kind, _)| *kind == thing) else {
        return;
    };
    let mut entity = commands.entity(add.entity);
    entity.insert_if_new(Visibility::default());
    let shown_whole = |(model, length): (Model, f32)| {
        let transform = Transform::from_scale(Vec3::splat(PICKUP_LENGTH / length));
        (Some(model), transform, 1.0)
    };
    let (model, transform, bracket_scale) = match thing {
        Thing::Item(kind) => shown_whole(item_model(kind)),
        Thing::Valuable(kind) => shown_whole(valuable_model(kind)),
        Thing::Material(kind) => shown_whole(material_model(kind)),
        Thing::Weapon(kind) => {
            let length = turret_reach(kind) + TURRET_BACK;
            let scale = PICKUP_LENGTH / length;
            // Its middle, not its mount, in the bracket's.
            let back = (turret_reach(kind) - TURRET_BACK) / 2.0 * scale;
            let transform = Transform::from_xyz(0.0, -back, 0.0).with_scale(Vec3::splat(scale));
            (Some(kind.into()), transform, 1.0)
        }
        Thing::Module(module) => {
            insert_module_pickup(
                &mut entity,
                module,
                &modules,
                &ship_models,
                accent,
                MODULE_PICKUP_LENGTH,
            );
            let bracket_scale = MODULE_PICKUP_LENGTH / PICKUP_LENGTH;
            (None, Transform::default(), bracket_scale)
        }
        Thing::DamagedPart(_) | Thing::Substance(_) => return,
    };
    entity.with_children(|parent| {
        let mut bracket = parent.spawn(Transform::from_scale(Vec3::new(
            bracket_scale,
            bracket_scale,
            1.0,
        )));
        models.insert_visuals(Model::PickupBracket, &mut bracket, Some(accent));
        if let Some(model) = model {
            let mut shown = parent.spawn(transform);
            models.insert_visuals(model, &mut shown, Some(accent));
        }
    });
}

/// A pickup a ship took is in its hold: hidden until the server's despawn arrives, and shown
/// again if a rollback puts it back.
fn hide_stowed_pickups(mut pickups: Query<(&PickupState, &mut Visibility), Changed<PickupState>>) {
    for (state, mut visibility) in &mut pickups {
        visibility.set_if_neq(match state {
            PickupState::Loose => Visibility::Inherited,
            PickupState::Stowed => Visibility::Hidden,
        });
    }
}

/// The warning light on top of a mine, blinking while the mine is live.
#[derive(Component)]
struct MineLight {
    /// How far through its blink it is (0..1).
    phase: f32,
}

/// The light the glowing bits of hazards cast around them, in their glow's colour.
const FIELD_MINE_LIGHT: LightPool = LightPool {
    radius: 8.0,
    brightness: 2.5,
    color: LinearRgba::rgb(1.9, 0.2, 0.15),
};
const DROPPED_MINE_LIGHT: LightPool = LightPool {
    color: LinearRgba::rgb(0.2, 0.45, 1.9),
    ..FIELD_MINE_LIGHT
};
const EMP_MINE_LIGHT: LightPool = LightPool {
    color: LinearRgba::rgb(0.2, 1.5, 1.8),
    ..FIELD_MINE_LIGHT
};
/// How high (m) over a mine its light shines from, so it falls on the tops of the rocks
/// around it, which are what the views see.
const MINE_LIGHT_HEIGHT: f32 = 3.5;
const SEEKER_FLAME_LIGHT: LightPool = LightPool {
    radius: 3.0,
    brightness: 0.5,
    color: LinearRgba::rgb(1.8, 0.6, 0.12),
};
pub(crate) const GRAPPLER_LENS_LIGHT: LightPool = LightPool {
    radius: 3.0,
    brightness: 0.35,
    color: LinearRgba::rgb(0.4, 1.4, 1.8),
};
pub(crate) const SCAVENGER_LENS_LIGHT: LightPool = LightPool {
    radius: 3.0,
    brightness: 0.35,
    color: LinearRgba::rgb(1.8, 1.0, 0.2),
};

/// Brighter than the hazards': it is to show that a depot's drones are at work.
pub(crate) const COLLECTOR_LENS_LIGHT: LightPool = LightPool {
    radius: 4.5,
    brightness: 1.2,
    color: LinearRgba::rgb(0.35, 1.8, 0.9),
};

/// The halo round a blinking mine's light, so it doesn't pass for a star: its radius
/// (m), and its brightness in the middle.
const MINE_GLOW_RADIUS: f32 = 2.6;
const MINE_GLOW_BRIGHTNESS: f32 = 1.2;

/// Rings and segments of a [`glow_disc`].
const GLOW_RINGS: u32 = 32;
const GLOW_SEGMENTS: u32 = 48;

/// How bright a glow is at `share` (0..1) of its radius: a bright middle and a long tail
/// that runs out smoothly at the rim.
fn glow_falloff(share: f32) -> f32 {
    let rim = 1.0 - share * share;
    rim * rim / (1.0 + (share / 0.08).powi(2))
}

/// A disc in the plane that fades out from its middle by its vertex colours, for a glow
/// without edges or bands. The rings lie closer together in the middle, where it fades
/// fastest.
pub(crate) fn glow_disc(radius: f32) -> Mesh {
    let mut positions = vec![[0.0, 0.0, 0.0]];
    let mut colors = vec![[1.0, 1.0, 1.0, 1.0]];
    let mut indices = Vec::new();
    for ring in 1..=GLOW_RINGS {
        let share = (ring as f32 / GLOW_RINGS as f32).powf(1.5);
        let glow = glow_falloff(share);
        let first = positions.len() as u32;
        for segment in 0..GLOW_SEGMENTS {
            let angle = segment as f32 / GLOW_SEGMENTS as f32 * std::f32::consts::TAU;
            let point = Vec2::from_angle(angle) * radius * share;
            positions.push([point.x, point.y, 0.0]);
            colors.push([glow, glow, glow, 1.0]);
            let (here, next) = (first + segment, first + (segment + 1) % GLOW_SEGMENTS);
            if ring == 1 {
                indices.extend([0, here, next]);
            } else {
                let (inner, inner_next) = (here - GLOW_SEGMENTS, next - GLOW_SEGMENTS);
                indices.extend([inner, here, next, inner, next, inner_next]);
            }
        }
    }
    let normals = vec![[0.0, 0.0, 1.0]; positions.len()];
    let uvs = vec![[0.0, 0.0]; positions.len()];
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
    .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, colors)
    .with_inserted_indices(Indices::U32(indices))
}

/// A horned casing (`Model::Mine`).
fn add_mine_visuals(add: On<Add<Mine>>, models: Res<Models>, mut commands: Commands) {
    models.insert_visuals(Model::Mine, &mut commands.entity(add.entity), None);
}

/// A warning light in a mine's iris, in its kind's colour (again if the kind arrives
/// after the mine). It is hidden with the mine itself, but the light it casts shows on what lies
/// around (PLAN §7.3).
fn add_mine_light(
    insert: On<Insert<MineKind>>,
    config: Res<MineConfig>,
    materials: Res<SolidMaterials>,
    mines: Query<(&MineKind, Option<&Children>)>,
    lights: Query<(), With<MineLight>>,
    mut commands: Commands,
    meshes: Res<SolidMeshes>,
) {
    let Ok((kind, children)) = mines.get(insert.entity) else {
        return;
    };
    for child in children.into_iter().flatten() {
        if lights.contains(*child) {
            commands.entity(*child).despawn();
        }
    }
    let (materials, pool) = match kind {
        MineKind::Field => (&materials.field_mine, FIELD_MINE_LIGHT),
        MineKind::Dropped => (&materials.dropped_mine, DROPPED_MINE_LIGHT),
        MineKind::Emp => (&materials.emp_mine, EMP_MINE_LIGHT),
    };
    commands.entity(insert.entity).with_child((
        MineLight {
            // Each mine out of step with the others.
            phase: (insert.entity.index_u32() as f32 * 0.618_034).fract(),
        },
        Mesh3d(meshes.mine_light.clone()),
        MeshMaterial3d(materials.light.clone()),
        Transform::from_xyz(0.0, 0.0, config.radius * 0.6),
        Visibility::Hidden,
        children![
            (pool, Transform::from_xyz(0.0, 0.0, MINE_LIGHT_HEIGHT)),
            (
                Mesh3d(meshes.mine_glow.clone()),
                MeshMaterial3d(materials.glow.clone()),
                // Above the light and the casing.
                Transform::from_xyz(0.0, 0.0, 0.3),
            ),
        ],
    ));
}

/// How often (Hz) a live mine blinks with no ship near, with one about to trigger it, and
/// once it is armed.
const MINE_BLINK_IDLE: f32 = 0.25;
const MINE_BLINK_CLOSE: f32 = 5.0;
const MINE_BLINK_ARMED: f32 = 10.0;
/// Distance (m) from which on a ship makes a mine blink faster.
const MINE_BLINK_RANGE: f32 = 30.0;
/// How long (s) a flash lasts, but at most this share of a blink: far away, a mine winks
/// shortly and stays dark for seconds.
const MINE_FLASH_SECS: f32 = 0.2;
const MINE_FLASH_SHARE: f32 = 0.5;

/// How often (Hz) an idle mine blinks with the nearest ship at `distance`: faster and faster
/// as it comes closer, up to `trigger_radius`, by the same factor per metre.
fn mine_blink_rate(distance: f32, trigger_radius: f32) -> f32 {
    let near = (MINE_BLINK_RANGE - distance) / (MINE_BLINK_RANGE - trigger_radius);
    MINE_BLINK_IDLE * (MINE_BLINK_CLOSE / MINE_BLINK_IDLE).powf(near.clamp(0.0, 1.0))
}

/// Live mines blink, the faster the closer a ship is. Only ships a view draws count, so a
/// mine doesn't tell of a hidden one.
fn blink_mines(
    time: Res<Time>,
    config: Res<MineConfig>,
    mines: Query<(&Mine, &GlobalTransform, &Children)>,
    ships: Query<(&GlobalTransform, &DrawnClarity), (With<Ship>, Without<ShipInactive>)>,
    mut lights: Query<(&mut MineLight, &mut Visibility)>,
) {
    for (mine, mine_transform, children) in &mines {
        let rate = match mine {
            Mine::Settling { .. } => None,
            Mine::Idle => {
                let nearest = ships
                    .iter()
                    .filter(|(_, drawn)| drawn.0.iter().any(|&clarity| clarity > 0.0))
                    .map(|(ship, _)| ship.translation().distance(mine_transform.translation()))
                    .fold(f32::INFINITY, f32::min);
                Some(mine_blink_rate(nearest, config.trigger_radius))
            }
            Mine::Armed { .. } => Some(MINE_BLINK_ARMED),
        };
        for &child in children {
            let Ok((mut light, mut visibility)) = lights.get_mut(child) else {
                continue;
            };
            // Summed up, as the rate changes: a phase from the time alone would jump.
            light.phase = (light.phase + rate.unwrap_or(0.0) * time.delta_secs()).fract();
            let on = rate
                .is_some_and(|rate| light.phase < (MINE_FLASH_SECS * rate).min(MINE_FLASH_SHARE));
            visibility.set_if_neq(if on {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            });
        }
    }
}

/// A winch in a claw ring (`Model::Grappler`), its beam emitter glowing on top. All of it
/// stays hidden with the grappler itself; its beam is drawn like a ship's.
fn add_grappler_visuals(
    add: On<Add<Grappler>>,
    config: Res<GrapplerConfig>,
    materials: Res<SolidMaterials>,
    models: Res<Models>,
    mut commands: Commands,
    meshes: Res<SolidMeshes>,
) {
    let mut grappler = commands.entity(add.entity);
    models.insert_visuals(Model::Grappler, &mut grappler, None);
    grappler.with_child((
        Mesh3d(meshes.grappler_lens.clone()),
        MeshMaterial3d(materials.grappler_lens.clone()),
        Transform::from_xyz(0.0, 0.0, config.radius * 0.5),
        children![GRAPPLER_LENS_LIGHT],
    ));
}

/// A tug with a glowing beam emitter in front: a scavenger's (`Model::Scavenger`) or a collector's
/// (`Model::Collector`), whose light is on only while it is at work (`depot`). All of it stays
/// hidden with the tug itself; its beam is drawn like a ship's.
fn add_tug_visuals(
    add: On<Add<Tug>>,
    tugs: Query<&Tug>,
    config: Res<TugConfig>,
    materials: Res<SolidMaterials>,
    models: Res<Models>,
    mut commands: Commands,
    meshes: Res<SolidMeshes>,
) {
    let Ok(tug) = tugs.get(add.entity) else {
        return;
    };
    let (model, lens_material, light) = match tug.kind {
        TugKind::Scavenger => (
            Model::Scavenger,
            &materials.scavenger_lens,
            SCAVENGER_LENS_LIGHT,
        ),
        TugKind::MachineCollector { .. } | TugKind::ShipCollector { .. } => (
            Model::Collector,
            &materials.collector_lens,
            COLLECTOR_LENS_LIGHT,
        ),
    };
    let radius = config.radius;
    let mut entity = commands.entity(add.entity);
    models.insert_visuals(model, &mut entity, None);
    entity.with_child((
        TugLens,
        Mesh3d(meshes.tug_lens.clone()),
        MeshMaterial3d(lens_material.clone()),
        Transform::from_xyz(0.0, radius * 0.5, radius * 0.42),
        children![light],
    ));
}

/// A tug's glowing beam emitter, with its light as a child.
#[derive(Component)]
pub(crate) struct TugLens;

/// The store inside a nest, scaled by how much it holds.
#[derive(Component)]
struct NestStore;

/// Substances at which a nest's store looks full.
const NEST_FULL_UNITS: f32 = 60.0;

/// A hexagonal hive of scrap plating (`Model::Nest`) with the substances it hoards glowing in
/// its pit. The store stays hidden with the nest itself.
fn add_nest_visuals(
    add: On<Add<Nest>>,
    config: Res<ScavengerConfig>,
    materials: Res<SolidMaterials>,
    models: Res<Models>,
    mut commands: Commands,
    meshes: Res<SolidMeshes>,
) {
    let mut nest = commands.entity(add.entity);
    models.insert_visuals(Model::Nest, &mut nest, None);
    nest.with_child((
        NestStore,
        Mesh3d(meshes.nest_store.clone()),
        MeshMaterial3d(materials.nest_store.clone()),
        Transform::from_xyz(0.0, 0.0, config.nest_radius * 0.1).with_scale(Vec3::ZERO),
    ));
}

/// The store grows with the substances in the nest.
fn fill_nests(
    nests: Query<(&Nest, &Children), Changed<Nest>>,
    mut stores: Query<&mut Transform, With<NestStore>>,
) {
    for (nest, children) in &nests {
        let scale = match nest.substances.units() {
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

/// A probe with a pink signal lamp on top: a belted ball with aerials (a basic probe), a
/// hexagonal body between four ducted thrusters (a drone), or such a drone under a wide detector
/// hoop (a prospector).
fn add_probe_visuals(
    add: On<Add<Probe>>,
    config: Res<ProbeConfig>,
    probes: Query<&Probe>,
    materials: Res<SolidMaterials>,
    models: Res<Models>,
    mut commands: Commands,
    meshes: Res<SolidMeshes>,
) {
    let Ok(probe) = probes.get(add.entity) else {
        return;
    };
    let radius = config.radius;
    let mut entity = commands.entity(add.entity);
    let model = match probe.kind {
        ProbeKind::Basic => Model::BasicProbe,
        ProbeKind::Drone { .. } | ProbeKind::Prospector { .. } => {
            let layout = [Vec2::X, Vec2::Y, Vec2::NEG_X, Vec2::NEG_Y]
                .map(|exhaust| Thruster {
                    position: exhaust * radius * 1.28,
                    exhaust,
                    size: 0.3,
                    gimbal: 0.0,
                    part: None,
                })
                .to_vec();
            entity.insert(Thrusters {
                layout,
                color: PROBE_COLOR,
            });
            match probe.kind {
                ProbeKind::Prospector { .. } => Model::Prospector,
                ProbeKind::Basic | ProbeKind::Drone { .. } => Model::DroneProbe,
            }
        }
    };
    models.insert_visuals(model, &mut entity, Some(&materials.probe_light));
    entity.with_child((
        Mesh3d(meshes.probe_lamp.clone()),
        MeshMaterial3d(materials.probe_light.clone()),
        Transform::from_xyz(0.0, 0.0, radius * 0.66),
    ));
}

/// A flare's glow: a soft halo round its white-hot core (radius in m, brightness in its
/// middle), so it reads from afar in open space, where its light has nothing to fall on.
/// It flickers.
const FLARE_GLOW_RADIUS: f32 = 5.0;
const FLARE_GLOW_BRIGHTNESS: f32 = 2.0;

/// The glow of a burning flare, which flickers.
#[derive(Component)]
struct FlareGlow;

/// A flare: a small white-hot ball in a glowing halo. Its light is the sim's
/// (`LightSource`, `crate::lighting`).
fn add_flare_visuals(
    add: On<Add<Flare>>,
    materials: Res<SolidMaterials>,
    mut commands: Commands,
    meshes: Res<SolidMeshes>,
) {
    commands.spawn((
        FlareGlow,
        Mesh3d(meshes.flare_glow.clone()),
        MeshMaterial3d(materials.flare_glow.clone()),
        // Above the flare's ball.
        Transform::from_xyz(0.0, 0.0, 0.3),
        ChildOf(add.entity),
    ));
    commands.entity(add.entity).insert((
        Mesh3d(meshes.flare.clone()),
        MeshMaterial3d(materials.flare.clone()),
    ));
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

/// A decoy: a noise maker shaped like a tiny ship (`Model::Decoy`), an amber lamp on top.
fn add_decoy_visuals(
    add: On<Add<Decoy>>,
    config: Res<DecoyConfig>,
    materials: Res<SolidMaterials>,
    models: Res<Models>,
    mut commands: Commands,
    meshes: Res<SolidMeshes>,
) {
    let mut decoy = commands.entity(add.entity);
    models.insert_visuals(Model::Decoy, &mut decoy, Some(&materials.decoy_light));
    decoy.with_child((
        Mesh3d(meshes.decoy_lamp.clone()),
        MeshMaterial3d(materials.decoy_light.clone()),
        Transform::from_xyz(0.0, 0.0, config.radius * 0.46),
    ));
}

/// A marker ring round each of a player's own probes (radius, m), so a small, dark probe
/// can be found against the stars, and how faint the ring of its scan range is.
const PROBE_MARKER_RADIUS: f32 = 0.7;
const PROBE_MARKER_ALPHA: f32 = 0.7;
const COLLECTOR_MARKER_RADIUS: f32 = 1.0;
const PROBE_RANGE_ALPHA: f32 = 0.1;
/// An arrow from a probe towards each ship it pinged: this long (m), shown this long (s)
/// after the ping, fading. Scans come every 0.5 s, so a ship that stays found keeps its
/// arrow.
const PING_ARROW_LENGTH: f32 = 2.2;
const PING_ARROW_SECS: f32 = 0.9;
/// Alarm red, like the arrows to rival transports.
const PING_ARROW_COLOR: Color = Color::srgb(1.0, 0.28, 0.22);

/// Around the view's own collector drone a marker ring, and around each of its own probes: a marker ring, and, unless it is a prospector, which
/// looks for no ships, a faint ring where its scan reaches and an arrow towards each tracked ship in its range (`crate::tracking`).
fn draw_probe_scans<const VIEW: usize>(
    mut gizmos: Gizmos<PlaneMarkGizmos<VIEW>>,
    tick: Res<SimTick>,
    config: Res<ProbeConfig>,
    views: Query<&PlayerView>,
    probes: Query<(&Probe, &Transform)>,
    tugs: Query<(&Tug, &Transform)>,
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
    for (tug, transform) in &tugs {
        if tug.is_collector_of(view.ship) {
            let here = transform.translation.truncate();
            gizmos
                .circle(
                    Isometry3d::from_translation(here.extend(BEAM_Z)),
                    COLLECTOR_MARKER_RADIUS,
                    COLLECTOR_DRONE_COLOR.with_alpha(PROBE_MARKER_ALPHA),
                )
                .resolution(20);
        }
    }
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
        match probe.kind {
            ProbeKind::Basic | ProbeKind::Drone { .. } => {}
            ProbeKind::Prospector { .. } => continue,
        }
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
    mut gizmos: Gizmos<PlaneMarkGizmos<VIEW>>,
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

/// A shelled red drone (`Model::Seeker`) with a thruster flame, which shows even if the
/// seeker is hidden.
fn add_seeker_visuals(
    add: On<Add<Seeker>>,
    materials: Res<SolidMaterials>,
    models: Res<Models>,
    mut commands: Commands,
    meshes: Res<SolidMeshes>,
) {
    let mut seeker = commands.entity(add.entity);
    models.insert_visuals(Model::Seeker, &mut seeker, None);
    seeker.with_child((
        SeekerFlame,
        Mesh3d(meshes.seeker_flame.clone()),
        MeshMaterial3d(materials.seeker_flame.clone()),
        Transform::default(),
        Visibility::Hidden,
        shines_by_itself(),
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
    sentries: Query<(&Sentry, &Machine, &Children)>,
    mut heads: Query<(&mut Transform, &Children), With<SentryHead>>,
    mut lamps: Query<&mut Visibility, With<ModelLamp>>,
) {
    for (sentry, machine, children) in &sentries {
        let aim = machine.is_working().then_some(sentry.aim);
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

/// The load bar of a transport while it takes canisters.
fn draw_transports(
    mut gizmos: Gizmos,
    config: Res<TransportConfig>,
    transports: Query<(&Transport, &Transform)>,
) {
    for (transport, transform) in &transports {
        let center = transform.translation.truncate();
        match transport.state {
            // A load bar beside the hull, filling towards the level at which it is full, while
            // it takes canisters. Its shield shows only in how it takes hits
            // (`crate::shield`), so there is no hull bar.
            TransportState::Waiting { .. } | TransportState::Docking { .. } => {
                let start = center + Vec2::new(-config.half_size.y, config.half_size.y + 1.5);
                let full = Vec2::X * config.half_size.y * 2.0;
                let load = transport.load().units();
                let capacity = load + transport.room(config.container_capacity);
                // The two parts side by side: over each other, the one underneath can win.
                let level = start + full * (load as f32 / capacity.max(1) as f32);
                gizmos.line(start.extend(BEAM_Z), level.extend(BEAM_Z), SUBSTANCE_COLOR);
                gizmos.line(
                    level.extend(BEAM_Z),
                    (start + full).extend(BEAM_Z),
                    Color::srgba(0.4, 0.4, 0.4, 0.5),
                );
            }
            TransportState::WarpingIn { .. }
            | TransportState::Aborted { .. }
            | TransportState::Berthing { .. }
            | TransportState::Departing { .. }
            | TransportState::Hauling { .. }
            | TransportState::LeavingEmpty { .. } => {}
        }
    }
}

/// Hairline gizmos for HUD-like marks that lie on the plane, like a technical drawing: one
/// logical pixel wide (`keep_hairlines_a_logical_pixel`). One group per view, on that view's
/// own render layer, as each marks what its own player needs. Marks that move with a ship or
/// stand still on the screen are `crate::screen_marks`.
#[derive(Default, Reflect, GizmoConfigGroup)]
pub(crate) struct PlaneMarkGizmos<const VIEW: usize>;

fn configure_plane_mark_gizmos(mut store: ResMut<GizmoConfigStore>) {
    fn configure<const VIEW: usize>(store: &mut GizmoConfigStore) {
        store.config_mut::<PlaneMarkGizmos<VIEW>>().0.render_layers =
            RenderLayers::layer(PlayerView::own_layer(VIEW));
    }
    configure::<0>(&mut store);
    configure::<1>(&mut store);
}

/// A gizmo line's width counts the pixels of the view's image, so a hairline takes as many as
/// a logical pixel has there: two on a Retina display, fewer at a lower `RenderScale`.
/// Set only when it changes, like the screen marks' (`screen_marks::keep_hairline_width`).
fn keep_hairlines_a_logical_pixel<const VIEW: usize>(
    mut store: ResMut<GizmoConfigStore>,
    views: Query<(&PlayerView, &Camera)>,
) {
    let image_scale_factor = views
        .iter()
        .find(|(view, _)| view.index == VIEW)
        .and_then(|(_, camera)| camera.target_scaling_factor());
    if let Some(image_scale_factor) = image_scale_factor {
        let width = hairline_width(image_scale_factor);
        if store.config::<PlaneMarkGizmos<VIEW>>().0.line.width != width {
            store.config_mut::<PlaneMarkGizmos<VIEW>>().0.line.width = width;
        }
    }
}

/// How wide (px of the view's image) a hairline is drawn in an image with this many pixels per
/// logical one. Never less than one: Bevy would draw it one wide all the same, but fainter.
fn hairline_width(image_scale_factor: f32) -> f32 {
    image_scale_factor.max(1.0)
}

/// The aim tick: a short hairline along the turret's heading, from this far out (m) and this
/// long, in the colour of its owner's marks. Like a mark on a protractor rather than a crosshair.
const AIM_TICK_DISTANCE: f32 = 6.5;
const AIM_TICK_LENGTH: f32 = 2.0;

/// Where the view's own ship is aiming, as a radial tick past its hull.
fn draw_aim_ticks(
    mut gizmos: Gizmos<ScreenMarkGizmos>,
    screens: ViewScreens,
    ships: Query<(&Turret, &Transform, Has<LocalShip>), (With<Ship>, Without<ShipInactive>)>,
) {
    for screen in screens.iter() {
        let Ok((turret, transform, is_local)) = ships.get(screen.view.ship) else {
            continue;
        };
        let direction = turret.direction();
        let start = transform.translation.truncate() + direction * AIM_TICK_DISTANCE;
        let end = start + direction * AIM_TICK_LENGTH;
        screen.plane_line(&mut gizmos, start, end, mark_color(is_local));
    }
}

/// The heading tick: with point-and-burn steering, a short hairline across where the hull
/// is turning to, while it still has this far (rad) to go. It lies across the direction, and
/// closer in than the aim tick starts, so the two read apart even where they point the same way.
const HEADING_TICK_MIN_ANGLE: f32 = 0.1;
const HEADING_TICK_DISTANCE: f32 = 5.0;
const HEADING_TICK_LENGTH: f32 = 1.0;
const HEADING_TICK_ALPHA: f32 = 0.6;
/// While the turn assist holds the turn back, the tick is broken: this share of it is left
/// out in the middle.
const HEADING_TICK_BLOCKED_GAP: f32 = 0.5;

/// Where the view's own ship is turning to with [`Steering::Point`]: a slow hull shows
/// it took the stick before it gets there.
fn draw_heading_ticks(
    mut gizmos: Gizmos<ScreenMarkGizmos>,
    screens: ViewScreens,
    ships: Query<
        (&ShipInput, &HullTurn, &Transform, Has<LocalShip>),
        (With<Ship>, Without<ShipInactive>),
    >,
) {
    for screen in screens.iter() {
        let Ok((input, hull_turn, transform, is_local)) = ships.get(screen.view.ship) else {
            continue;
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
            continue;
        };
        let hull = (transform.rotation * Vec3::Y).truncate();
        if hull.angle_to(target).abs() < HEADING_TICK_MIN_ANGLE {
            continue;
        }
        let color = mark_color(is_local).with_alpha(HEADING_TICK_ALPHA);
        let center = transform.translation.truncate() + target * HEADING_TICK_DISTANCE;
        let across = target.perp() * HEADING_TICK_LENGTH / 2.0;
        let gap = match hull_turn {
            HullTurn::Free => 0.0,
            HullTurn::Blocked => HEADING_TICK_BLOCKED_GAP,
        };
        for side in [-across, across] {
            screen.plane_line(&mut gizmos, center + side * gap, center + side, color);
        }
    }
}

/// How far the charge line reaches, as a share of the way from the middle of the view to its
/// edge, and how strong it is when the charge starts and when it is full.
const CHARGE_LINE_REACH: f32 = 0.95;
const CHARGE_LINE_ALPHA: [f32; 2] = [0.35, 0.9];

/// While a charge cannon charges, a line along its barrel, growing stronger with the charge:
/// drawn for every ship the view's player sees, so the target can see it coming. It reaches
/// almost to the edge of the view from a ship in its middle, as the view's own is, and any
/// other ship's is as long, wherever in the view it is.
fn draw_charge_lines(
    mut gizmos: Gizmos<ScreenMarkGizmos>,
    tick: Res<SimTick>,
    config: Res<ChargeCannonConfig>,
    sight: LocalSight,
    screens: ViewScreens,
    ships: Query<
        (Entity, &Weapons, &Turret, &Transform, Has<LocalShip>),
        (With<Ship>, Without<ShipInactive>),
    >,
) {
    for screen in screens.iter() {
        let half_size = screen.size() / 2.0;
        let (Some(middle), Some(corner)) =
            (screen.to_plane(half_size), screen.to_plane(Vec2::ZERO))
        else {
            continue;
        };
        let seen = (corner - middle).abs();
        for (ship, weapons, turret, transform, is_local) in &ships {
            let Weapon::ChargeCannon(ChargeCannon {
                charge: Charge::Charging { since_tick },
                ..
            }) = *weapons.active()
            else {
                continue;
            };
            let clarity = sight.clarity(screen.view, ship);
            if clarity <= 0.0 {
                continue;
            }
            let charge = config.charge(since_tick, tick.0);
            let [weakest, strongest] = CHARGE_LINE_ALPHA;
            let alpha = weakest.lerp(strongest, charge) * clarity;
            let direction = turret.direction();
            let start = transform.translation.truncate() + direction * config.muzzle_offset;
            let reach =
                distance_to_edge(seen, direction) * CHARGE_LINE_REACH - config.muzzle_offset;
            let color = mark_color(is_local).with_alpha(alpha);
            let points: Vec<_> = fading_line(start, direction * reach, color).collect();
            for pair in points.windows(2) {
                let [(from, from_color), (to, to_color)] = [pair[0], pair[1]];
                screen.plane_line_gradient(&mut gizmos, [from, to], [from_color, to_color]);
            }
        }
    }
}

/// How far it is along `direction` (a unit vector) from the middle of a rectangle to its edge,
/// `half_size` from the middle.
fn distance_to_edge(half_size: Vec2, direction: Vec2) -> f32 {
    (half_size / direction.abs()).min_element()
}

/// The points of a line that ends in nothing: in full `color` for the first half of `reach`
/// from `start`, then fading out smoothly towards the end of it.
fn fading_line(start: Vec2, reach: Vec2, color: Color) -> impl Iterator<Item = (Vec2, Color)> {
    const STEPS: usize = 16;
    (0..=STEPS).map(move |step| {
        let along = step as f32 / STEPS as f32;
        (start + reach * along, faded(color, along))
    })
}

/// The colour of a line that ends in nothing at the share `along` of its length.
fn faded(color: Color, along: f32) -> Color {
    let fade = 1.0 - ((along - 0.5) / 0.5).clamp(0.0, 1.0);
    let strength = fade * fade * (3.0 - 2.0 * fade);
    color.with_alpha(color.alpha() * strength)
}

/// Evac pointer size and its distance from the view's edges (logical px). At the top and
/// the bottom, they keep clear of the HUD's panels.
const POINTER_SHAFT: f32 = 22.0;
/// Each head line runs back this far along and across the shaft: a 90° head.
const POINTER_HEAD_LENGTH: f32 = 9.0;
const POINTER_EDGE_INSET: f32 = 24.0;

/// How an edge pointer is drawn.
#[derive(Clone, Copy)]
enum PointerStyle {
    /// Three hairlines.
    Hairline,
    /// Hairlines with the substance's sign in place of the shaft: a block of Brack, a shard of
    /// Halcene, a drop of Morvane.
    Substance(DepositKind),
    /// Likewise, two thirds as big: for what is there for the player alone and can be many.
    SmallSubstance(DepositKind),
    /// As small, with a ring for gas.
    SmallGas,
    /// Half again as big, each line three logical pixels wide: for what must catch the eye.
    Bold,
}

/// Arrows at a view's edge towards what is out of it.
struct EdgePointers<'a> {
    screen: ViewScreen<'a>,
    /// The view's rectangle, inset, that the arrows sit on.
    min: Vec2,
    max: Vec2,
    center: Vec2,
}

impl<'a> EdgePointers<'a> {
    fn new(screen: ViewScreen<'a>) -> Self {
        let size = screen.size();
        Self {
            min: Vec2::new(POINTER_EDGE_INSET, crate::hud::POINTER_TOP_INSET),
            max: size - Vec2::new(POINTER_EDGE_INSET, crate::hud::POINTER_BOTTOM_INSET),
            center: size / 2.0,
            screen,
        }
    }

    /// Where on the plane the view's centre is.
    fn view_centre(&self) -> Option<Vec2> {
        self.screen.to_plane(self.center)
    }

    /// Whether `target` is in the inset view.
    fn in_view(&self, target: Vec2) -> bool {
        self.screen
            .to_screen(target)
            .is_some_and(|target| target.cmpge(self.min).all() && target.cmple(self.max).all())
    }

    /// Draws an arrow towards `target` where the line to it from the view's centre leaves
    /// the inset view, if it is out of view.
    fn draw(
        &self,
        gizmos: &mut Gizmos<ScreenMarkGizmos>,
        target: Vec2,
        color: Color,
        style: PointerStyle,
    ) {
        let Some(target) = self.screen.to_screen(target) else {
            return;
        };
        let (min, max, center) = (self.min, self.max, self.center);
        if target.cmpge(min).all() && target.cmple(max).all() {
            return;
        }
        let offset = target - center;
        let limit = Vec2::select(offset.cmpgt(Vec2::ZERO), max - center, center - min);
        let scale = (limit / offset.abs()).min_element();
        let direction = offset.normalize();
        let (size, strokes): (f32, &[f32]) = match style {
            PointerStyle::Hairline | PointerStyle::Substance(_) => (1.0, &[0.0]),
            PointerStyle::SmallSubstance(_) | PointerStyle::SmallGas => (0.66, &[0.0]),
            PointerStyle::Bold => (1.5, &[-1.0, 0.0, 1.0]),
        };
        let tip = center + offset * scale;
        let head_base = tip - direction * POINTER_HEAD_LENGTH * size;
        let tail = head_base - direction * POINTER_SHAFT * size;
        let side = direction.perp() * POINTER_HEAD_LENGTH * size;
        let mut lines = vec![[head_base - side, tip], [head_base + side, tip]];
        // Along the shaft from its tail (0..1), and across it.
        let at = |along: f32, across: f32| tail.lerp(head_base, along) + side * across;
        // The sign in place of the shaft.
        let sign: Vec<Vec2> = match style {
            PointerStyle::Hairline | PointerStyle::Bold => {
                lines.push([tail, tip]);
                Vec::new()
            }
            PointerStyle::Substance(kind) | PointerStyle::SmallSubstance(kind) => match kind {
                DepositKind::Brack => {
                    vec![at(0.1, 0.7), at(0.9, 0.7), at(0.9, -0.7), at(0.1, -0.7)]
                }
                DepositKind::Halcene => {
                    vec![at(1.0, 0.0), at(0.5, 0.7), at(0.0, 0.0), at(0.5, -0.7)]
                }
                DepositKind::Morvane => (0..=10)
                    .map(|step| {
                        let angle = (step as f32 / 10.0 - 0.5) * 1.5 * std::f32::consts::PI;
                        at(0.35 - 0.35 * angle.cos(), 0.75 * angle.sin())
                    })
                    .chain([at(1.0, 0.0)])
                    .collect(),
            },
            PointerStyle::SmallGas => {
                let middle = tail.midpoint(head_base);
                let radius = side.length() * 0.8;
                (0..12)
                    .map(|step| Vec2::from_angle(step as f32 / 12.0 * std::f32::consts::TAU))
                    .map(|towards| middle + towards * radius)
                    .collect()
            }
        };
        let next = sign.iter().cycle().skip(1);
        lines.extend(sign.iter().zip(next).map(|(&from, &to)| [from, to]));
        for [from, to] in lines {
            // Strokes side by side, a pixel apart across the line.
            let across = (to - from).normalize_or_zero().perp();
            for stroke in strokes {
                let shift = across * *stroke;
                self.screen.line(gizmos, from + shift, to + shift, color);
            }
        }
    }
}

/// Arrow at the view's edge towards a transport (ours or someone else's) that is out of
/// view: three hairlines.
fn draw_evac_pointers(
    mut gizmos: Gizmos<ScreenMarkGizmos>,
    screens: ViewScreens,
    active_ships: Query<(), (With<Ship>, Without<ShipInactive>)>,
    transports: Query<(&Transport, &Transform)>,
) {
    for screen in screens.iter() {
        let ship = screen.view.ship;
        if !active_ships.contains(ship) {
            continue;
        }
        let pointers = EdgePointers::new(screen);
        let view_centre = pointers.view_centre();
        for (transport, transform) in &transports {
            let target = match transport.state {
                // The nearest point of the lane, which matters more than the beacon at its end.
                TransportState::WarpingIn { lane, .. } => {
                    view_centre.map_or(transport.beacon, |point| lane.closest_point(point))
                }
                TransportState::Aborted { .. } => continue,
                TransportState::Waiting { .. }
                | TransportState::Docking { .. }
                | TransportState::Berthing { .. }
                | TransportState::Departing { .. }
                | TransportState::Hauling { .. }
                | TransportState::LeavingEmpty { .. } => transform.translation.truncate(),
            };
            let color = evac_color(transport.caller == ship);
            pointers.draw(&mut gizmos, target, color, PointerStyle::Hairline);
        }
    }
}

/// Half the diagonal (m) of the diamond round a tracked ship in view.
const TRACK_MARK_RADIUS: f32 = 2.6;

/// Towards each ship the view's ship tracks (`crate::tracking`): a bold arrow at the view's
/// edge like an evac pointer, in the track's pink, or a diamond round it in view.
fn draw_track_pointers(
    mut gizmos: Gizmos<ScreenMarkGizmos>,
    tick: Res<SimTick>,
    screens: ViewScreens,
    active_ships: Query<(), (With<Ship>, Without<ShipInactive>)>,
    known_contacts: KnownContacts,
) {
    for screen in screens.iter() {
        let ship = screen.view.ship;
        if !active_ships.contains(ship) {
            continue;
        }
        let pointers = EdgePointers::new(screen);
        let color = crate::tracking::TRACK_COLOR;
        for contact in known_contacts.of(ship) {
            if !crate::tracking::is_tracked(&contact, tick.0) {
                continue;
            }
            let target = contact.position;
            if pointers.in_view(target) {
                let corners = [Vec2::X, Vec2::Y, Vec2::NEG_X, Vec2::NEG_Y]
                    .map(|corner| target + corner * TRACK_MARK_RADIUS);
                for (index, from) in corners.into_iter().enumerate() {
                    let to = corners[(index + 1) % corners.len()];
                    pointers.screen.plane_line(&mut gizmos, from, to, color);
                }
            } else {
                pointers.draw(&mut gizmos, target, color, PointerStyle::Bold);
            }
        }
    }
}

/// Towards where a Guard squad warped in, while the notice shows: a bold arrow at the
/// view's edge in the Guards' accent (`crate::guards`). In view, the flash says it.
fn draw_guard_arrival_pointers(
    mut gizmos: Gizmos<ScreenMarkGizmos>,
    screens: ViewScreens,
    active_ships: Query<(), (With<Ship>, Without<ShipInactive>)>,
    arrivals: Query<&Position, With<GuardArrival>>,
) {
    for screen in screens.iter() {
        let ship = screen.view.ship;
        if !active_ships.contains(ship) {
            continue;
        }
        let pointers = EdgePointers::new(screen);
        let color = crate::guards::GUARD_ACCENT;
        for position in &arrivals {
            pointers.draw(&mut gizmos, position.0, color, PointerStyle::Bold);
        }
    }
}

/// The dashes of a lane's sides, and the gaps between them (m).
const LANE_DASH: f32 = 0.8;
/// How far (m) a lane's ticks reach out from its sides, and its front.
const LANE_TICK: f32 = 0.6;
const LANE_FRONT_OVERHANG: f32 = 1.6;
/// How far (m) apart the two lines of the front are.
const LANE_FRONT_GAP: f32 = 0.4;
/// The length (m) of the corners round the place where the transport will stand.
const LANE_CORNER: f32 = 1.4;

/// The lane of a transport warping in, drawn like a diagram in hairlines of the caller's evac
/// colour: dashed sides from the edge, a tick for every second of the countdown, and the
/// place where the hull will stand in corners round a cross. A front moves along it, the
/// sides solid behind it, and reaches the end as the transport comes. Over everything, as a lane
/// with rocks in it is the one to see.
fn draw_warp_lanes(
    mut gizmos: Gizmos<ScreenMarkGizmos>,
    screens: ViewScreens,
    tick: Res<SimTick>,
    config: Res<TransportConfig>,
    transports: Query<&Transport>,
) {
    let screens: Vec<_> = screens.iter().collect();
    for (transport, screen) in transports
        .iter()
        .flat_map(|transport| screens.iter().map(move |screen| (transport, screen)))
    {
        let TransportState::WarpingIn { lane, warp_tick } = transport.state else {
            continue;
        };
        let color = evac_color(transport.caller == screen.view.ship);
        let along = lane.direction();
        let across = along.perp();
        // From and to so far (m) across the lane and along it.
        let mut line = |from: [f32; 2], to: [f32; 2]| {
            let [from, to] = [from, to].map(|[x, y]| lane.start + across * x + along * y);
            screen.plane_line(&mut gizmos, from, to, color);
        };
        let length = lane.length();
        let telegraph = config.telegraph_ticks.max(1) as f32;
        let share_left = (warp_tick.saturating_sub(tick.0) as f32 / telegraph).min(1.0);
        let front = length * (1.0 - share_left);
        let side = config.lane_width * 0.5;
        let seconds = telegraph / TICK_HZ as f32;

        for x in [-side, side] {
            line([x, 0.0], [x, front]);
            for dash in 0..(length / (LANE_DASH * 2.0)).ceil() as u32 {
                let start = dash as f32 * LANE_DASH * 2.0;
                let end = (start + LANE_DASH).min(length);
                if end > front {
                    line([x, start.max(front)], [x, end]);
                }
            }
            for second in 1..seconds.ceil() as u32 {
                let y = length * second as f32 / seconds;
                line([x, y], [x + x.signum() * LANE_TICK, y]);
            }
            for (y, inward) in [(length - config.half_size.y * 2.0, 1.0), (length, -1.0)] {
                line([x, y], [x - x.signum() * LANE_CORNER, y]);
                line([x, y], [x, y + inward * LANE_CORNER]);
            }
        }
        // A double line, unlike any other in the drawing.
        let overhang = side + LANE_FRONT_OVERHANG;
        for y in [front, front - LANE_FRONT_GAP] {
            line([-overhang, y], [overhang, y]);
        }
        let middle = length - config.half_size.y;
        line([-0.5, middle], [0.5, middle]);
        line([0.0, middle - 0.5], [0.0, middle + 0.5]);
    }
}

/// Towards each extraction zone out of view: a hairline arrow at the view's edge, in the
/// zones' colour.
fn draw_zone_pointers(
    mut gizmos: Gizmos<ScreenMarkGizmos>,
    screens: ViewScreens,
    active_ships: Query<(), (With<Ship>, Without<ShipInactive>)>,
    zones: Query<&ExtractionZone>,
) {
    for screen in screens.iter() {
        let ship = screen.view.ship;
        if !active_ships.contains(ship) {
            continue;
        }
        let pointers = EdgePointers::new(screen);
        for zone in &zones {
            pointers.draw(
                &mut gizmos,
                zone.centre(),
                ZONE_COLOR,
                PointerStyle::Hairline,
            );
        }
    }
}

/// Towards each motherlode out of view an arrow with its sign at the view's edge, in its substances'
/// colour: everyone knows where they are.
fn draw_motherlode_pointers(
    mut gizmos: Gizmos<ScreenMarkGizmos>,
    substance_config: Res<SubstanceConfig>,
    drill_config: Res<DrillConfig>,
    screens: ViewScreens,
    active_ships: Query<(), (With<Ship>, Without<ShipInactive>)>,
    rocks: Query<(&SubstanceDeposit, &Position), With<Asteroid>>,
) {
    for screen in screens.iter() {
        let ship = screen.view.ship;
        if !active_ships.contains(ship) {
            continue;
        }
        let pointers = EdgePointers::new(screen);
        for (deposit, position) in &rocks {
            if substance_config.is_motherlode(deposit, &drill_config) {
                let color = substance_color(deposit.kind.substance());
                pointers.draw(
                    &mut gizmos,
                    position.0,
                    color,
                    PointerStyle::Substance(deposit.kind),
                );
            }
        }
    }
}

/// At most this many arrows to a ship's finds, the nearest, so they stay readable.
const MAX_FIND_POINTERS: usize = 5;

/// For what a view's ship has its prospectors for: a small arrow with its sign towards each of the
/// nearest rocks they found that is out of view (motherlodes have their own), and an arrow in the
/// probes' pink towards each drone that is; likewise one towards its collector drone.
fn draw_prospecting_pointers(
    mut gizmos: Gizmos<ScreenMarkGizmos>,
    substance_config: Res<SubstanceConfig>,
    drill_config: Res<DrillConfig>,
    screens: ViewScreens,
    ships: Query<(&Survey, &Position), (With<Ship>, Without<ShipInactive>)>,
    rocks: Query<&Position, With<Asteroid>>,
    probes: Query<(&Probe, &Transform)>,
    tugs: Query<(&Tug, &Transform)>,
) {
    for screen in screens.iter() {
        let ship = screen.view.ship;
        let Ok((survey, here)) = ships.get(ship) else {
            continue;
        };
        let pointers = EdgePointers::new(screen);
        let mut finds: Vec<(f32, Vec2, Color, PointerStyle)> = survey
            .finds
            .iter()
            .filter_map(|find| {
                let (color, style) = match &find.finding {
                    Finding::Substances(deposit)
                        if substance_config.is_motherlode(deposit, &drill_config) =>
                    {
                        return None;
                    }
                    Finding::Substances(deposit) => (
                        substance_color(deposit.kind.substance()),
                        PointerStyle::SmallSubstance(deposit.kind),
                    ),
                    Finding::Gas(_) => (ETHRINE_COLOR, PointerStyle::SmallGas),
                };
                let position = rocks.get(find.rock).ok()?.0;
                (!pointers.in_view(position))
                    .then(|| (position.distance(here.0), position, color, style))
            })
            .collect();
        finds.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, position, color, style) in finds.into_iter().take(MAX_FIND_POINTERS) {
            pointers.draw(&mut gizmos, position, color, style);
        }
        for (probe, transform) in &probes {
            if probe.owner == ship && probe.kind.item() == ItemKind::Prospector {
                let drone = transform.translation.truncate();
                pointers.draw(&mut gizmos, drone, PROBE_COLOR, PointerStyle::Hairline);
            }
        }
        for (tug, transform) in &tugs {
            if tug.is_collector_of(ship) {
                let drone = transform.translation.truncate();
                let color = COLLECTOR_DRONE_COLOR;
                pointers.draw(&mut gizmos, drone, color, PointerStyle::Hairline);
            }
        }
    }
}

/// Each extraction zone's rim: a dashed hairline square just inside its cell's edges on the
/// plane, centred on each side so the corners match. (Its name is the HUD's,
/// `hud::plane_labels`.)
fn draw_zone_rims<const VIEW: usize>(
    mut gizmos: Gizmos<PlaneMarkGizmos<VIEW>>,
    views: Query<&PlayerView>,
    active_ships: Query<(), (With<Ship>, Without<ShipInactive>)>,
    zones: Query<&ExtractionZone>,
) {
    let shown = views
        .iter()
        .any(|view| view.index == VIEW && active_ships.contains(view.ship));
    if !shown {
        return;
    }
    for zone in &zones {
        let area = zone.area().inflate(-ZONE_RIM_INSET);
        let corners = [
            area.min,
            Vec2::new(area.max.x, area.min.y),
            area.max,
            Vec2::new(area.min.x, area.max.y),
        ];
        let side = area.width();
        let dashes = (side / (ZONE_RIM_DASH * 2.0)).floor() as u32;
        let first = (side - (dashes as f32 * 2.0 - 1.0) * ZONE_RIM_DASH) * 0.5;
        for (index, from) in corners.into_iter().enumerate() {
            let along = (corners[(index + 1) % corners.len()] - from) / side;
            for dash in 0..dashes {
                let start = from + along * (first + dash as f32 * ZONE_RIM_DASH * 2.0);
                let end = start + along * ZONE_RIM_DASH;
                gizmos.line(start.extend(GRID_Z), end.extend(GRID_Z), ZONE_COLOR);
            }
        }
    }
}

/// The parts of beams each view's ship has in line of sight ([`SeenBeam`]), of ships, grapplers
/// and scavengers alike, with what flows along them. The holder and the target may be hidden and
/// stay so.
/// They use the interpolated `Transform`s so the line stays glued to the meshes.
fn draw_beams<const VIEW: usize>(
    mut gizmos: Gizmos<SightGizmos<VIEW>>,
    views: Query<&PlayerView>,
    time: Res<Time>,
    config: Res<BeamConfig>,
    holders: Query<(Entity, &TractorBeam, &Transform)>,
    reveal: Res<RevealAll>,
    surroundings: Surroundings,
    eyes: Query<(&Transform, &Optics), Without<ShipInactive>>,
    targets: Query<&Transform>,
    holds: Query<(Option<&Hold>, &Salvage)>,
    hold_config: Res<HoldConfig>,
    inputs: Query<&ShipInput>,
    stores: BeamedStores,
    locks: Query<(&ControlledShip, &BeamLock)>,
) {
    let Some(view) = views.iter().find(|view| view.index == VIEW) else {
        return;
    };
    let secs = time.elapsed_secs();
    let locked = |holder: Entity| {
        locks
            .iter()
            .any(|(ship, lock)| ship.0 == holder && lock.is_locked())
    };
    // Without a ship to see from, everything is in sight, as for the materials.
    let eye = eyes.get(view.ship).ok().filter(|_| !reveal.0);
    let seen_beam = |from: Vec2, to: Vec2| SeenBeam {
        from,
        to,
        seen: match eye {
            Some((eye, optics)) => {
                surroundings.beam_in_view(from, to, eye.translation.truncate(), optics.range)
            }
            None => vec![0.0..1.0],
        },
    };
    for (holder, beam, holder_tf) in &holders {
        let from = holder_tf.translation.truncate();
        match *beam {
            TractorBeam::Searching { direction } => {
                let reach = direction.normalize_or_zero() * config.range;
                let color = Color::srgba(0.4, 0.9, 1.0, 0.12);
                seen_beam(from, from + reach).draw(&mut gizmos, FADE_STEP, |along| {
                    (from + reach * along, faded(color, along))
                });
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
                // Slack: dim cyan, or amber while the inventory overlay locks it. Taut:
                // bright, shifting to hot white-red near the limit.
                let slack = if locked(holder) {
                    LOCKED_BEAM_COLOR
                } else {
                    Color::srgba(0.3, 0.8, 1.0, 0.35)
                };
                let taut = Color::srgb(1.0, 0.5, 0.4);
                let color = slack.mix(&taut, tension.clamp(0.0, 1.0));
                let seen = seen_beam(from, anchor);
                if seen.shows_end() {
                    gizmos.circle(
                        Isometry3d::from_translation(anchor.extend(BEAM_Z)),
                        0.25,
                        color,
                    );
                }
                let hold = holds.get(holder).ok();
                // Substances going between the hold and a canister or a synthesizer's store
                // (`transfer_canisters`).
                let transfer = inputs
                    .get(holder)
                    .ok()
                    .and_then(canister_action)
                    .filter(|(carried, ..)| *carried == CarriedCanister::Towed(target));
                let (filling, emptying) = match (transfer, stores.get(target), hold) {
                    (Some((_, transfer, kind)), Some(store), Some((hold, _))) => match transfer {
                        CanisterTransfer::Fill => (
                            hold.is_none_or(|hold| hold.substances().units_of(kind) > 0)
                                && store.takes(kind),
                            false,
                        ),
                        CanisterTransfer::Empty => (
                            false,
                            store.substances.units_of(kind) > 0
                                && hold
                                    .is_none_or(|hold| hold.room_for_substances(&hold_config) > 0),
                        ),
                    },
                    _ => (false, false),
                };
                // A derelict's hatch opening into the hold (`salvage`).
                let salvaging = hold.is_some_and(|(_, salvage)| {
                    salvage.hatch().is_some_and(|(body, _)| body == target)
                });
                // A pickup flying into the hold (`inventory::take_pickups`).
                let taking_in = beam.taking_in().is_some();
                let flow = match (filling, salvaging || emptying || taking_in) {
                    (true, _) => Some(BeamFlow::Out),
                    (false, true) => Some(BeamFlow::In),
                    (false, false) => None,
                };
                match flow {
                    Some(flow) => draw_flowing_beam(&mut gizmos, &seen, flow, color, secs),
                    None => seen.draw(&mut gizmos, f32::INFINITY, |along| {
                        (from.lerp(anchor, along), color)
                    }),
                }
                if filling {
                    draw_value_flow(&mut gizmos, &seen, BeamFlow::Out, secs);
                } else if emptying {
                    draw_value_flow(&mut gizmos, &seen, BeamFlow::In, secs);
                }
            }
            TractorBeam::Idle | TractorBeam::Broken => {}
        }
    }
}

/// A beam from its holder to its end, and the parts of it a view's ship has in line of sight.
struct SeenBeam {
    from: Vec2,
    to: Vec2,
    /// Shares of the way from `from` to `to`.
    seen: Vec<std::ops::Range<f32>>,
}

impl SeenBeam {
    fn length(&self) -> f32 {
        self.from.distance(self.to)
    }

    /// Whether the very end is in sight. It may lie on the surface of what the beam holds, so
    /// what counts is just before it.
    fn shows_end(&self) -> bool {
        self.seen.last().is_some_and(|part| part.end >= 1.0)
    }

    /// Draws the parts in sight, `step` (m) at a time: `look` gives the point and the colour at a
    /// share of the way.
    fn draw<Config: GizmoConfigGroup>(
        &self,
        gizmos: &mut Gizmos<Config>,
        step: f32,
        look: impl Fn(f32) -> (Vec2, Color),
    ) {
        for part in &self.seen {
            let length = (part.end - part.start) * self.length();
            let steps = (length / step).ceil().max(1.0) as usize;
            gizmos.linestrip_gradient((0..=steps).map(|index| {
                let share = index as f32 / steps as f32;
                let (point, color) = look(part.start.lerp(part.end, share));
                (point.extend(BEAM_Z), color)
            }));
        }
    }
}

/// Which way something flows along a beam: out from its holder, or in to it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum BeamFlow {
    Out,
    In,
}

impl BeamFlow {
    /// How far (m) from where it flows from the point at the share `along` of a beam of
    /// `length` lies.
    fn distance(self, along: f32, length: f32) -> f32 {
        match self {
            BeamFlow::Out => along * length,
            BeamFlow::In => (1.0 - along) * length,
        }
    }
}

/// Spacing (m) of the points where a searching beam's fade is drawn.
const FADE_STEP: f32 = 1.0;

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
/// the holder.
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

/// Spreads each attached beam's lights between its holder and its anchor.
fn light_beams(
    holders: Query<(&TractorBeam, &Transform, &Children)>,
    targets: Query<&Transform, Without<BeamLight>>,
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
                (anchor, tension.clamp(0.0, 1.0))
            }),
            TractorBeam::Searching { .. } | TractorBeam::Idle | TractorBeam::Broken => None,
        };
        for &child in children {
            let Ok((light, mut pool, mut transform)) = lights.get_mut(child) else {
                continue;
            };
            let Some((anchor, tension)) = attached else {
                if pool.brightness != 0.0 {
                    pool.brightness = 0.0;
                }
                continue;
            };
            let along = (light.index as f32 + 0.5) / BEAM_LIGHTS as f32;
            let point = holder_tf.translation.lerp(anchor, along).with_z(BEAM_Z);
            transform.translation = holder_tf.rotation.inverse() * (point - holder_tf.translation);
            *pool = LightPool {
                brightness: BEAM_LIGHT_BRIGHTNESS * (1.0 + tension),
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

/// A beam that something flows along: its brightness swells and dims in a gentle wave
/// travelling that way, so a beam that moves loot reads apart from one that just holds on.
fn draw_flowing_beam<Config: GizmoConfigGroup>(
    gizmos: &mut Gizmos<Config>,
    beam: &SeenBeam,
    flow: BeamFlow,
    color: Color,
    secs: f32,
) {
    let length = beam.length();
    let alpha = color.alpha();
    beam.draw(gizmos, 0.2, |along| {
        let distance = flow.distance(along, length);
        let wave = (std::f32::consts::TAU * (distance - secs * BEAM_FLOW_SPEED)
            / BEAM_FLOW_WAVELENGTH)
            .sin();
        let brightness = 0.55 + 0.45 * wave;
        (
            beam.from.lerp(beam.to, along),
            color.with_alpha(alpha * brightness),
        )
    });
}

/// Spacing (m) of the bursts of light that carry value along a beam.
const VALUE_FLOW_SPACING: f32 = 3.0;
/// How fast (m/s) they travel.
const VALUE_FLOW_SPEED: f32 = 9.0;
/// Length (m) of one ripple of the wave they ride on, and its amplitude (m).
const VALUE_FLOW_RIPPLE: f32 = 0.9;
const VALUE_FLOW_AMPLITUDE: f32 = 0.18;

/// Value moving along a beam: bursts of wavy light travelling with the flow, which flatten and
/// fade towards both ends.
fn draw_value_flow<Config: GizmoConfigGroup>(
    gizmos: &mut Gizmos<Config>,
    beam: &SeenBeam,
    flow: BeamFlow,
    secs: f32,
) {
    let length = beam.length();
    if length < 0.5 {
        return;
    }
    let across = (beam.to - beam.from).perp() / length;
    let travelled = secs * VALUE_FLOW_SPEED;
    beam.draw(gizmos, 0.1, |along| {
        let distance = flow.distance(along, length);
        // Bright where a burst is, dark between them; both move with the flow.
        let phase = ((distance - travelled) / VALUE_FLOW_SPACING).rem_euclid(1.0);
        let burst = (1.0 - (phase - 0.5).abs() * 2.0).powi(3);
        let taper = (distance.min(length - distance) / 1.0).clamp(0.0, 1.0);
        let ripple =
            (std::f32::consts::TAU * (distance - travelled * 1.5) / VALUE_FLOW_RIPPLE).sin();
        (
            beam.from.lerp(beam.to, along) + across * ripple * VALUE_FLOW_AMPLITUDE * burst * taper,
            SUBSTANCE_COLOR.with_alpha(0.15 + 0.85 * burst * taper),
        )
    });
}

/// The turret model of the weapon it shows; turned from the sim's [`Turret`] angle.
#[derive(Component)]
pub struct TurretModel(pub WeaponKind);

/// A system rather than an `Add<Ship>` observer: the flames depend on `LocalShip`,
/// which is inserted after the ship is spawned, and the model on `ShipStats`, which the
/// fitting brings.
#[allow(clippy::too_many_arguments)]
fn add_ship_visuals(
    ships: Query<
        (
            Entity,
            &ShipStats,
            &ShipColor,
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
    for (ship, stats, &color, is_local, weapons, is_guard) in &ships {
        let materials = materials.of_ship(color, is_guard);
        let mut hull = commands.entity(ship);
        hull.insert(Thrusters {
            layout: thruster_layout(stats, &modules),
            color: match is_guard {
                true => crate::guards::GUARD_LIGHT,
                false => mark_color(is_local),
            },
        });
        if is_guard {
            insert_guard_model(&mut hull, stats, &guard_models, &mut scene_materials);
        } else {
            insert_ship_model(
                &mut hull,
                &stats.into(),
                &modules,
                &ship_models,
                ShipFinish::Livery(&materials.hull_paint),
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
/// fitting it requires by default, then again once the replicated one arrives. So does its paint
/// follow its colour.
fn rebuild_ship_models(
    mut ships: Query<
        (
            Entity,
            &ShipStats,
            &ShipColor,
            &Children,
            &mut Thrusters,
            Has<GuardShip>,
        ),
        (With<Ship>, Or<(Changed<ShipStats>, Changed<ShipColor>)>),
    >,
    mut barrels: Query<&mut Barrel>,
    parts: Query<(), With<ShipModelPart>>,
    modules: Res<ModuleConfig>,
    materials: Res<SolidMaterials>,
    mut scene_materials: ResMut<Assets<SceneMaterial>>,
    (ship_models, guard_models): (Res<ShipModelAssets>, Res<GuardModelAssets>),
    mut meshes: ResMut<Assets<Mesh>>,
    mut commands: Commands,
) {
    for (ship, stats, &color, children, mut thrusters, is_guard) in &mut ships {
        // `add_ship_visuals` has just built it.
        if thrusters.is_added() {
            continue;
        }
        let materials = materials.of_ship(color, is_guard);
        let turret_paint = scene_materials.get(&materials.turret_paint);
        for &child in children {
            // The barrel's own material follows (`gun`).
            if let (Ok(mut barrel), Some(paint)) = (barrels.get_mut(child), turret_paint) {
                barrel.cold_color = paint.base.base_color.to_linear();
                barrel.cold_emissive = paint.base.emissive;
            }
            if parts.contains(child) {
                commands.entity(child).despawn();
            }
        }
        thrusters.layout = thruster_layout(stats, &modules);
        if is_guard {
            insert_guard_model(
                &mut commands.entity(ship),
                stats,
                &guard_models,
                &mut scene_materials,
            );
            continue;
        }
        insert_ship_model(
            &mut commands.entity(ship),
            &stats.into(),
            &modules,
            &ship_models,
            ShipFinish::Livery(&materials.hull_paint),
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
    known_deposits: KnownDeposits,
    rock_surfaces: RockSurfaces,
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
        MeshMaterial3d(
            rock_surfaces
                .material(known_deposits.in_rock(insert.entity))
                .clone(),
        ),
    ));
}

/// The arena's edge, a red line.
fn draw_arena_edge(mut gizmos: Gizmos, arena: Res<ArenaConfig>) {
    for side in arena.edge() {
        gizmos.line(
            side.from.extend(0.0),
            side.to.extend(0.0),
            Color::srgba(1.0, 0.3, 0.2, 0.6),
        );
    }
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
    fn hairlines_are_a_logical_pixel_wide_but_never_less_than_a_real_one() {
        assert_eq!(hairline_width(2.0), 2.0, "Retina");
        assert_eq!(hairline_width(1.5), 1.5, "Retina at 75 %");
        assert_eq!(hairline_width(1.0), 1.0);
        assert_eq!(hairline_width(0.5), 1.0, "50 % on a plain display");
    }

    #[test]
    fn a_line_from_the_middle_ends_at_the_nearest_edge_on_its_way() {
        let wide = Vec2::new(50.0, 30.0);
        assert_eq!(distance_to_edge(wide, Vec2::X), 50.0);
        assert_eq!(distance_to_edge(wide, Vec2::NEG_Y), 30.0);
        let narrow = Vec2::new(20.0, 30.0);
        let diagonal = Vec2::new(-1.0, 1.0).normalize();
        assert!((distance_to_edge(narrow, diagonal) - 20.0 * 2f32.sqrt()).abs() < 1e-3);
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
    fn mines_blink_faster_as_a_ship_comes_closer() {
        assert_eq!(mine_blink_rate(f32::INFINITY, 4.0), MINE_BLINK_IDLE);
        assert!((mine_blink_rate(4.0, 4.0) - MINE_BLINK_CLOSE).abs() < 1e-4);
        let rates: Vec<f32> = (4..=30)
            .map(|distance| mine_blink_rate(distance as f32, 4.0))
            .collect();
        assert!(rates.is_sorted_by(|closer, further| closer > further));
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

    /// Every view draws what shines on a hidden or glimpsed ship, in full, down to its children.
    /// The materials cover it where the view's ship has no line of sight.
    #[test]
    fn what_shines_on_a_hidden_ship_is_drawn_in_every_view() {
        let mut screen = split_screen();
        let rival = screen.rival;
        let world = screen.app.world_mut();
        let flame = world.spawn((shines_by_itself(), ChildOf(rival))).id();
        let tip = world.spawn(ChildOf(flame)).id();
        world
            .get_mut::<Sight>(screen.ships[1])
            .unwrap()
            .glimpsed
            .push(Glimpse {
                entity: rival,
                clarity: 0.4,
            });
        assert_eq!(screen.layers(rival), view_layers(&[1]));
        for entity in [flame, tip] {
            assert_eq!(screen.layers(entity), RenderLayers::default());
            let tag = screen.app.world().get::<MeshTag>(entity);
            for view in [0, 1] {
                assert_eq!(crate::glimpse::tag_clarity(tag, view), 1.0);
            }
        }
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
