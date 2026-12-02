//! The mining laser's beam (PLAN §4), on the turret model. Presentation only.
//!
//! While a ship's mining laser is on (`Weapons::fires_mining_laser`), a thin, bright red
//! beam runs from the emitter's lens to the first thing along it, or out to its range. The
//! client casts it from its own state, as the sim does (`MiningLaserBeam`). Where it burns,
//! a red pool of light flickers and sparks fly off the surface: orange off rock, yellow off
//! a hull, blue off a shield, where the beam stops at the shield's outline.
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

use crate::hit::{HIT_Z, HitAssets, spawn_sparks};
use crate::lighting::LightPool;
use crate::render::{MINING_LASER_COLOR, TurretModel};
use crate::shield::{ShieldOutline, onto_shield};

/// Height of the beam in the turret's frame: the emitter's axis
/// (`tools/cad/kyper_cad/player.py`).
pub(crate) const LASER_AXIS_Z: f32 = 0.16;
/// The beam's bright core and its wider glow (m).
const CORE_RADIUS: f32 = 0.035;
const GLOW_RADIUS: f32 = 0.12;
/// How much the beam's width flickers, and how fast (Hz).
const FLICKER: f32 = 0.2;
const FLICKER_HZ: f32 = 23.0;
/// Spark bursts a second where it burns, and how far they fly (1 for a bolt's).
const SPARKS_PER_SECOND: f32 = 14.0;
const SPARK_STRENGTH: f32 = 0.6;
/// The pool of light where it burns, pulled back this far (m) along the beam, so it lights
/// the side facing the shooter.
const SPOT: LightPool = LightPool {
    radius: 2.4,
    brightness: 1.0,
    color: LinearRgba::rgb(1.8, 0.35, 0.18),
};
const SPOT_PULL_BACK: f32 = 0.3;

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

#[derive(Resource)]
struct LaserAssets {
    /// A unit cylinder along +Y from 0 to 1, scaled to the beam's length.
    mesh: Handle<Mesh>,
    core: Handle<StandardMaterial>,
    glow: Handle<StandardMaterial>,
}

impl FromWorld for LaserAssets {
    fn from_world(world: &mut World) -> Self {
        let mesh = world.resource_mut::<Assets<Mesh>>().add(
            Cylinder::new(1.0, 1.0)
                .mesh()
                .resolution(8)
                .build()
                .translated_by(Vec3::Y * 0.5),
        );
        let mut materials = world.resource_mut::<Assets<StandardMaterial>>();
        let core = materials.add(StandardMaterial {
            base_color: Color::srgb(1.0, 0.85, 0.8),
            emissive: LinearRgba::rgb(16.0, 4.0, 3.0),
            unlit: true,
            ..default()
        });
        let glow = materials.add(StandardMaterial {
            base_color: MINING_LASER_COLOR.with_alpha(0.35),
            emissive: LinearRgba::rgb(3.0, 0.4, 0.25),
            unlit: true,
            alpha_mode: AlphaMode::Add,
            ..default()
        });
        Self { mesh, core, glow }
    }
}

/// A mining laser turret's beam: scaled along +Y to the beam's length.
#[derive(Component)]
struct LaserBeamModel {
    /// When (s, elapsed) it throws its next sparks.
    next_sparks_secs: f32,
}

/// The pool of light where a mining laser burns, a child of its turret model.
#[derive(Component)]
struct LaserSpot;

/// Gives each mining laser turret its beam and light, both off.
fn add_laser_beams(
    turrets: Query<(Entity, &TurretModel), Added<TurretModel>>,
    config: Res<MiningLaserConfig>,
    assets: Res<LaserAssets>,
    mut commands: Commands,
) {
    for (turret, TurretModel(weapon)) in &turrets {
        if *weapon != WeaponKind::MiningLaser {
            continue;
        }
        commands.entity(turret).with_children(|turret| {
            turret
                .spawn((
                    Name::new("Laser beam"),
                    LaserBeamModel {
                        next_sparks_secs: 0.0,
                    },
                    Transform::from_xyz(0.0, config.muzzle_offset, LASER_AXIS_Z),
                    Visibility::Hidden,
                ))
                .with_children(|beam| {
                    for (material, radius) in
                        [(&assets.core, CORE_RADIUS), (&assets.glow, GLOW_RADIUS)]
                    {
                        beam.spawn((
                            Mesh3d(assets.mesh.clone()),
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
    mut beams: Query<(&mut LaserBeamModel, &mut Transform, &mut Visibility)>,
    mut spots: Query<(&mut LightPool, &mut Transform), (With<LaserSpot>, Without<LaserBeamModel>)>,
    burnt: Query<Burnt, (Without<LaserBeamModel>, Without<LaserSpot>)>,
    pickups: Query<(), With<Pickup>>,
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
        let (mut model, mut beam_transform, mut visibility) =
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
            // Halfway up a rock's side, like the hit effects.
            let z = body.shape.map_or(HIT_Z, |shape| shape.height * 0.5);
            Some((target, surface, at, z))
        });
        let length = match burning {
            Some((_, _, at, _)) => (at - beam.start).dot(*beam.direction).max(0.0),
            None => beam.length,
        };

        *visibility = Visibility::Inherited;
        beam_transform.scale = Vec3::new(flicker, length, flicker);
        if let Some((mut light, mut light_transform)) =
            spot_entity.and_then(|spot| spots.get_mut(spot).ok())
        {
            light.brightness = if burning.is_some() {
                SPOT.brightness * flicker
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
        if now < model.next_sparks_secs {
            continue;
        }
        model.next_sparks_secs = now + 1.0 / SPARKS_PER_SECOND;
        let seed = ship.to_bits() as u32 ^ now.to_bits();
        let sparks = spawn_sparks(
            &mut commands,
            &hit_assets,
            surface,
            at.extend(z),
            -*beam.direction,
            SPARK_STRENGTH,
            seed,
        );
        if let Some(Propagate(layers)) = layers {
            commands.entity(sparks).insert(layers.clone());
        }
    }
}
