//! The mining laser's beam (PLAN §4), on the turret model. Presentation only.
//!
//! While a ship's mining laser is on (`Weapons::fires_mining_laser`), a thin, bright red
//! beam runs from the emitter's lens to the first thing along it, or out to its range. The
//! client casts it from its own state, as the sim does (`MiningLaserBeam`). It fades along
//! its length as it weakens (`MiningLaserConfig::strength`), so how bright it burns shows
//! how hard it hits. Where it burns, a red pool of light flickers and sparks fly off the
//! surface: orange off rock, yellow off a hull, blue off a shield, where the beam stops at
//! the shield's outline. Both dim with the beam's strength there.
//!
//! The beam and its light are children of the turret model, so they show only in the
//! views that see the shooter; the sparks go into the same views.
//!
//! Its steady wear on a shield isn't a hit: [`LaserTargets`] tells the shield effects
//! which drops in charge are the laser's (`crate::shield`).

use avian2d::prelude::{Position, SpatialQuery};
use bevy::{
    app::Propagate, camera::visibility::RenderLayers, ecs::entity::EntityHashSet, prelude::*,
};
use kyper_sim::prelude::*;

use crate::hit::{HIT_Z, HitAssets, ROCK_HIT_Z, spawn_sparks};
use crate::lighting::{LightPool, SceneBuffers, SceneMaterial, SightFog, scene_material};
use crate::render::{MINING_LASER_COLOR, TurretModel};
use crate::shield::{ShieldOutline, onto_shield};

/// Height of the beam in the turret's frame: the emitter's axis
/// (`tools/cad/kyper_cad/turrets.py`).
pub(crate) const LASER_AXIS_Z: f32 = 0.188;
/// The beam's bright core and its wider glow (m).
const CORE_RADIUS: f32 = 0.035;
const GLOW_RADIUS: f32 = 0.12;
/// How much the beam's width flickers, and how fast (Hz).
const FLICKER: f32 = 0.2;
const FLICKER_HZ: f32 = 23.0;
/// Spark bursts a second where it burns at full strength, and how far they fly (1 for a
/// bolt's).
const SPARKS_PER_SECOND: f32 = 14.0;
const SPARK_STRENGTH: f32 = 0.6;
/// Below this strength where it burns, it throws no sparks.
const MIN_SPARK_STRENGTH: f32 = 0.1;
/// Sides of the beam's tube, and the spacing (m) of its rings where it fades.
const BEAM_SIDES: usize = 8;
const FADE_RING_SPACING: f32 = 0.5;
/// The beam's core is so bright (it blooms) that it would look full strength until its
/// strength is nearly gone, so its alpha falls with this power of the strength instead.
const FADE_POWER: f32 = 3.0;
/// The pool of light where it burns, pulled back this far (m) along the beam, so it lights
/// the side facing the shooter.
const SPOT: LightPool = LightPool {
    radius: 2.4,
    brightness: 1.0,
    color: LinearRgba::rgb(1.8, 0.35, 0.18),
};
const SPOT_PULL_BACK: f32 = 0.3;
/// The beam itself lights what it passes: this many pools spread along it, each as strong
/// as the beam where it sits.
const BEAM_LIGHTS: usize = 3;
const BEAM_LIGHT: LightPool = LightPool {
    radius: 2.0,
    brightness: 0.3,
    color: LinearRgba::rgb(1.8, 0.35, 0.18),
};

pub fn plugin(app: &mut App) {
    app.init_resource::<LaserAssets>()
        .init_resource::<LaserTargets>()
        .add_systems(Update, (add_laser_beams, aim_laser_beams).chain());
}

/// What the mining lasers burn this frame.
#[derive(Resource, Default)]
pub(crate) struct LaserTargets(EntityHashSet);

impl LaserTargets {
    pub(crate) fn contains(&self, entity: Entity) -> bool {
        self.0.contains(&entity)
    }
}

/// The beam's materials. Both add their light, scaled by the beam mesh's vertex alpha, so
/// the beam fades where it weakens.
#[derive(Resource)]
struct LaserAssets {
    core: Handle<SceneMaterial>,
    glow: Handle<SceneMaterial>,
}

impl FromWorld for LaserAssets {
    fn from_world(world: &mut World) -> Self {
        let scene_buffers = world.resource::<SceneBuffers>().clone();
        let mut materials = world.resource_mut::<Assets<SceneMaterial>>();
        let mut add = |base: StandardMaterial| {
            materials.add(scene_material(&scene_buffers, base, SightFog::Fogged))
        };
        let core = add(StandardMaterial {
            base_color: Color::srgb(1.0, 0.85, 0.8),
            emissive: LinearRgba::rgb(16.0, 4.0, 3.0),
            unlit: true,
            alpha_mode: AlphaMode::Add,
            ..default()
        });
        let glow = add(StandardMaterial {
            base_color: MINING_LASER_COLOR.with_alpha(0.35),
            emissive: LinearRgba::rgb(3.0, 0.4, 0.25),
            unlit: true,
            alpha_mode: AlphaMode::Add,
            ..default()
        });
        Self { core, glow }
    }
}

/// A mining laser turret's beam, along +Y from the lens. Its mesh is its own: a tube of
/// radius 1 (its core and glow scale it) as long as the beam, rebuilt as the beam changes.
#[derive(Component)]
struct LaserBeamModel {
    mesh: Handle<Mesh>,
    /// When (s, elapsed) it throws its next sparks.
    next_sparks_secs: f32,
}

/// One of the [`BEAM_LIGHTS`] along a beam, the `index`th from the lens.
#[derive(Component)]
struct LaserBeamLight {
    index: usize,
}

/// The beam's tube, `length` (m) along +Y, with each ring's vertex alpha following the
/// laser's strength at that distance ([`FADE_POWER`]): rings at both ends, where the fade starts and every
/// [`FADE_RING_SPACING`] through the fade.
fn beam_mesh(length: f32, config: &MiningLaserConfig) -> Mesh {
    let mut rings = vec![0.0];
    let mut along = config.full_strength_range;
    while along < length {
        rings.push(along);
        along += FADE_RING_SPACING;
    }
    rings.push(length.max(0.0));

    let mut positions = Vec::with_capacity(rings.len() * BEAM_SIDES);
    let mut normals = Vec::with_capacity(rings.len() * BEAM_SIDES);
    let mut colors = Vec::with_capacity(rings.len() * BEAM_SIDES);
    for &y in &rings {
        let alpha = config.strength(y).powf(FADE_POWER);
        for side in 0..BEAM_SIDES {
            let angle = side as f32 / BEAM_SIDES as f32 * std::f32::consts::TAU;
            let (sin, cos) = angle.sin_cos();
            positions.push([cos, y, sin]);
            normals.push([cos, 0.0, sin]);
            colors.push([1.0, 1.0, 1.0, alpha]);
        }
    }
    let mut indices = Vec::with_capacity((rings.len() - 1) * BEAM_SIDES * 6);
    for ring in 0..rings.len() - 1 {
        let base = (ring * BEAM_SIDES) as u32;
        let next = base + BEAM_SIDES as u32;
        for side in 0..BEAM_SIDES as u32 {
            let around = (side + 1) % BEAM_SIDES as u32;
            indices.extend([
                base + side,
                next + side,
                base + around,
                base + around,
                next + side,
                next + around,
            ]);
        }
    }
    Mesh::new(
        bevy::mesh::PrimitiveTopology::TriangleList,
        bevy::asset::RenderAssetUsages::default(),
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
    .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, colors)
    .with_inserted_indices(bevy::mesh::Indices::U32(indices))
}

/// The pool of light where a mining laser burns, a child of its turret model.
#[derive(Component)]
struct LaserSpot;

/// Gives each mining laser turret its beam and light, both off.
fn add_laser_beams(
    turrets: Query<(Entity, &TurretModel), Added<TurretModel>>,
    config: Res<MiningLaserConfig>,
    assets: Res<LaserAssets>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut commands: Commands,
) {
    for (turret, TurretModel(weapon)) in &turrets {
        if *weapon != WeaponKind::MiningLaser {
            continue;
        }
        let mesh = meshes.add(beam_mesh(0.0, &config));
        commands.entity(turret).with_children(|turret| {
            turret
                .spawn((
                    Name::new("Laser beam"),
                    LaserBeamModel {
                        mesh: mesh.clone(),
                        next_sparks_secs: 0.0,
                    },
                    Transform::from_xyz(0.0, config.muzzle_offset, LASER_AXIS_Z),
                    Visibility::Hidden,
                ))
                .with_children(|beam| {
                    for index in 0..BEAM_LIGHTS {
                        beam.spawn((
                            Name::new("Laser beam light"),
                            LaserBeamLight { index },
                            BEAM_LIGHT,
                        ));
                    }
                    for (material, radius) in
                        [(&assets.core, CORE_RADIUS), (&assets.glow, GLOW_RADIUS)]
                    {
                        beam.spawn((
                            Mesh3d(mesh.clone()),
                            MeshMaterial3d(material.clone()),
                            Transform::from_scale(Vec3::new(radius, 1.0, radius)),
                        ));
                    }
                });
            turret.spawn((
                Name::new("Laser spot"),
                LaserSpot,
                LightPool {
                    brightness: 0.0,
                    ..SPOT
                },
                Transform::from_xyz(0.0, config.muzzle_offset, LASER_AXIS_Z),
            ));
        });
    }
}

/// What a laser burns: its surface and the body's position, rotation, shield outline and
/// height.
#[derive(bevy::ecs::query::QueryData)]
struct Burnt {
    position: &'static Position,
    transform: &'static Transform,
    shield: Option<&'static Shield>,
    stats: Option<&'static ShipStats>,
    shape: Option<&'static AsteroidShape>,
}

/// Sets each mining laser's beam from its ship: shown while it is on, as long as the beam
/// reaches, with its light and sparks where it burns.
#[allow(clippy::too_many_arguments)]
fn aim_laser_beams(
    time: Res<Time>,
    spatial: SpatialQuery,
    config: Res<MiningLaserConfig>,
    transport_config: Res<TransportConfig>,
    hit_assets: Res<HitAssets>,
    ships: Query<(
        &Weapons,
        &ShipInput,
        &Turret,
        &Position,
        Has<ShipInactive>,
        Option<&Propagate<RenderLayers>>,
    )>,
    turrets: Query<(&ChildOf, &Children), With<TurretModel>>,
    mut beams: Query<(
        &mut LaserBeamModel,
        &mut Transform,
        &mut Visibility,
        &Children,
    )>,
    mut beam_lights: Query<
        (&LaserBeamLight, &mut LightPool, &mut Transform),
        (Without<LaserBeamModel>, Without<LaserSpot>),
    >,
    mut spots: Query<
        (&mut LightPool, &mut Transform),
        (
            With<LaserSpot>,
            Without<LaserBeamModel>,
            Without<LaserBeamLight>,
        ),
    >,
    burnt: Query<
        Burnt,
        (
            Without<LaserBeamModel>,
            Without<LaserSpot>,
            Without<LaserBeamLight>,
        ),
    >,
    pickups: Query<(), With<Pickup>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut targets: ResMut<LaserTargets>,
    mut commands: Commands,
) {
    targets.0.clear();
    let now = time.elapsed_secs();
    let flicker = 1.0 + FLICKER * (now * FLICKER_HZ * std::f32::consts::TAU).sin();
    for (child_of, children) in &turrets {
        let Some(beam_entity) = children.iter().find(|&child| beams.contains(child)) else {
            continue;
        };
        let spot_entity = children.iter().find(|&child| spots.contains(child));
        let ship = child_of.parent();
        let Ok((weapons, input, turret, position, inactive, layers)) = ships.get(ship) else {
            continue;
        };
        let (mut model, mut beam_transform, mut visibility, beam_children) =
            beams.get_mut(beam_entity).expect("found above");
        if inactive || !weapons.fires_mining_laser(input) {
            visibility.set_if_neq(Visibility::Hidden);
            if let Some((mut light, _)) = spot_entity.and_then(|spot| spots.get_mut(spot).ok()) {
                light.brightness = 0.0;
            }
            continue;
        }

        let beam = MiningLaserBeam::cast(
            &spatial,
            &config,
            &pickups,
            ship,
            position.0,
            turret.direction(),
        );
        // Where it burns: on a shield, where the beam crosses its outline.
        let burning = beam.target.and_then(|target| {
            let body = burnt.get(target).ok()?;
            let surface = HitSurface::of(body.shield, body.shape.is_some());
            let at = match surface {
                HitSurface::Shield => onto_shield(
                    beam.end(),
                    beam.direction,
                    body.position.0,
                    body.transform.rotation,
                    &ShieldOutline::of(body.stats, &transport_config),
                ),
                HitSurface::Hull | HitSurface::Rock => beam.end(),
            };
            let z = match body.shape {
                Some(_) => ROCK_HIT_Z,
                None => HIT_Z,
            };
            Some((target, surface, at, z))
        });
        let length = match burning {
            Some((_, _, at, _)) => (at - beam.start).dot(*beam.direction).max(0.0),
            None => beam.length,
        };

        *visibility = Visibility::Inherited;
        beam_transform.scale = Vec3::new(flicker, 1.0, flicker);
        if let Some(mut mesh) = meshes.get_mut(&model.mesh) {
            *mesh = beam_mesh(length, &config);
        }
        let strength = config.strength(length);
        for &child in beam_children {
            let Ok((light, mut pool, mut light_transform)) = beam_lights.get_mut(child) else {
                continue;
            };
            let along = length * (light.index as f32 + 0.5) / BEAM_LIGHTS as f32;
            pool.brightness = BEAM_LIGHT.brightness * flicker * config.strength(along);
            light_transform.translation.y = along;
        }
        if let Some((mut light, mut light_transform)) =
            spot_entity.and_then(|spot| spots.get_mut(spot).ok())
        {
            light.brightness = if burning.is_some() {
                SPOT.brightness * flicker * strength
            } else {
                0.0
            };
            light_transform.translation.y =
                config.muzzle_offset + (length - SPOT_PULL_BACK).max(0.0);
        }

        let Some((target, surface, at, z)) = burning else {
            continue;
        };
        targets.0.insert(target);
        if now < model.next_sparks_secs || strength < MIN_SPARK_STRENGTH {
            continue;
        }
        model.next_sparks_secs = now + 1.0 / (SPARKS_PER_SECOND * strength);
        let seed = ship.to_bits() as u32 ^ now.to_bits();
        let sparks = spawn_sparks(
            &mut commands,
            &hit_assets,
            surface,
            at.extend(z),
            -*beam.direction,
            SPARK_STRENGTH * strength,
            seed,
        );
        if let Some(Propagate(layers)) = layers {
            commands.entity(sparks).insert(layers.clone());
        }
    }
}
