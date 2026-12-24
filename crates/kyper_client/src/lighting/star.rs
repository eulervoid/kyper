//! The star as Bevy's sun (PLAN §7.4): a `DirectionalLight` along the sim's star, with one
//! shadow cascade over the light area and soft shadows (PCSS) that sharpen near the caster
//! and widen with distance. Only what casts a shadow in the sim casts one on screen.

use bevy::{
    light::{CascadeShadowConfigBuilder, DirectionalLightShadowMap, NotShadowCaster},
    prelude::*,
};
use kyper_sim::prelude::*;
use kyper_sim::slice::ShadowCaster;

use super::STAR_COLOR;
use crate::graphics::GraphicsMode;

pub(super) fn plugin(app: &mut App) {
    app.register_type::<StarLooks>()
        .init_resource::<StarLooks>()
        .insert_resource(DirectionalLightShadowMap { size: 4096 })
        .add_systems(Startup, spawn_star)
        .add_systems(PostUpdate, (follow_star, cast_only_from_solid_bodies));
}

/// How the star's light looks (F2).
#[derive(Resource, Reflect, Debug, Clone, PartialEq)]
#[reflect(Resource)]
pub struct StarLooks {
    /// The star's size as PCSS sees it (`DirectionalLight::soft_shadow_size`): how fast a
    /// shadow's edge softens with distance from its caster. 0 gives hard shadows.
    pub soft_shadow_size: f32,
}

impl Default for StarLooks {
    fn default() -> Self {
        Self {
            soft_shadow_size: 0.6,
        }
    }
}

/// The view-space depths the shadow cascade covers: the plane lies 70–85 m below the follow
/// cameras, rocks and fog a few metres above and below it.
const SHADOW_NEAR: f32 = 40.0;
const SHADOW_FAR: f32 = 110.0;

fn spawn_star(mut commands: Commands) {
    // With exposure 1 (`SceneLooks`), a white surface facing the star is `STAR_COLOR`
    // bright, as before Bevy's lights: Lambert divides by π.
    let brightest = STAR_COLOR.max_element();
    commands.spawn((
        Name::new("Star"),
        DirectionalLight {
            color: Color::LinearRgba(LinearRgba::from_vec3(STAR_COLOR / brightest)),
            illuminance: brightest * std::f32::consts::PI,
            shadow_maps_enabled: true,
            ..default()
        },
        CascadeShadowConfigBuilder {
            num_cascades: 1,
            minimum_distance: SHADOW_NEAR,
            maximum_distance: SHADOW_FAR,
            ..default()
        }
        .build(),
        Transform::default(),
    ));
}

/// Point the star along the sim's (possibly turning) star, and keep its softness on the knob.
fn follow_star(
    tick: Res<SimTick>,
    config: Res<LightConfig>,
    looks: Res<StarLooks>,
    mode: Res<GraphicsMode>,
    mut stars: Query<(&mut Transform, &mut DirectionalLight)>,
) {
    let towards_star = config.star_vector(*tick);
    let soft_shadow_size =
        (mode.soft_shadows() && looks.soft_shadow_size > 0.0).then_some(looks.soft_shadow_size);
    for (mut transform, mut light) in &mut stars {
        let rotation = Transform::default()
            .looking_to(-towards_star, Vec3::Z)
            .rotation;
        if transform.rotation != rotation {
            transform.rotation = rotation;
        }
        if light.soft_shadow_size != soft_shadow_size {
            light.soft_shadow_size = soft_shadow_size;
        }
    }
}

/// On a mesh that never casts a star shadow, though it is part of a solid body: a lamp on a
/// hull, whose shadow the low star would stretch over many metres.
#[derive(Component)]
#[require(NotShadowCaster)]
pub struct ShadowlessLamp;

/// A solid body that only the client knows, outside of any match: the base station. It casts
/// star shadows like those of the sim.
#[derive(Component)]
pub struct SolidScenery;

/// Only solid bodies (asteroids, derelicts: what has a sim [`ShadowCaster`], and
/// [`SolidScenery`]) cast star shadows, as in the sim: ships, pickups, projectiles, effects, the grid and the dust don't.
/// A mesh belongs to a body if it or an ancestor is one. Runs after the frame's spawns, so a
/// new mesh already has its parent; a body's caster may come later than its meshes.
fn cast_only_from_solid_bodies(
    new_meshes: Query<Entity, Added<Mesh3d>>,
    new_bodies: Query<Entity, Added<ShadowCaster>>,
    casters: Query<(), Or<(With<ShadowCaster>, With<SolidScenery>)>>,
    parents: Query<&ChildOf>,
    children: Query<&Children>,
    lamps: Query<(), With<ShadowlessLamp>>,
    mut commands: Commands,
) {
    for mesh in &new_meshes {
        let of_a_body = std::iter::once(mesh)
            .chain(parents.iter_ancestors(mesh))
            .any(|entity| casters.contains(entity));
        if !of_a_body {
            commands.entity(mesh).insert(NotShadowCaster);
        }
    }
    for body in &new_bodies {
        for entity in std::iter::once(body).chain(children.iter_descendants(body)) {
            if !lamps.contains(entity) {
                commands.entity(entity).remove::<NotShadowCaster>();
            }
        }
    }
}
