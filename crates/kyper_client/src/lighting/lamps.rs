//! The game's lamps as Bevy lights (PLAN §7.4). A sim `LightSource` (ship lights, flares, sentry
//! searchlights, mining rigs' work lights) shines as a `PointLight` (its pool) and a `SpotLight` (its cone); a
//! client `LightPool` (flashes, engines, projectiles, the laser's spot, shield bursts) as a
//! `PointLight`. Both are children of what gives them off, but on every view's render layers,
//! whatever views draw that: each view draws their light wherever its ship sees what they
//! light (`lamp_shown` in `slice_visibility.wesl`, PLAN §7.3). Their shape is the
//! sim's (`kyper_sim::Lamp`), so what looks lit is lit: they shine from their owner, in the
//! plane, softened near their source as the sim's lamps are ([`PlaneLamp`]).
//!
//! The plane's cross-sections block every lamp ([`PlaneLamp`], `slice_rows`). A Bevy
//! shadow map costs about 0.13 ms per spotlight here and a point light's cube about 3.7 ms
//! (in the spike), so only the few spotlights nearest the cameras get one ([`LampLooks`]),
//! and point lights never do.

use std::f32::consts::PI;

use bevy::{
    app::{Propagate, PropagateOver},
    camera::visibility::RenderLayers,
    prelude::*,
    transform::TransformSystems,
};
use kyper_sim::prelude::*;

use super::{
    DEPOT_LIGHT_COLOR, FLARE_LIGHT_COLOR, LightPool, RIG_LIGHT_COLOR, SHIP_LIGHT_COLOR,
    SYNTHESIZER_LIGHT_COLOR, slice_rows::PlaneLamp,
};
use crate::camera::FollowCamera;
use crate::graphics::GraphicsMode;
use crate::sentry::SentryStance;

pub(super) fn plugin(app: &mut App) {
    app.register_type::<LampLooks>()
        .init_resource::<LampLooks>()
        .add_observer(light_pool_lamp)
        .add_systems(
            PostUpdate,
            (shine_sim_lights, shine_light_pools, budget_shadow_maps)
                .chain()
                .before(TransformSystems::Propagate),
        );
}

/// How the lamps look (F2).
#[derive(Resource, Reflect, Debug, Clone, PartialEq)]
#[reflect(Resource)]
pub struct LampLooks {
    /// How many spotlights (the sim's cones, nearest the cameras and brightest first) get a
    /// real shadow map, so the rocks' 3D shapes shadow them. The rest are blocked by the
    /// cross-sections only. Each costs about 0.13 ms.
    pub shadowed_spotlights: usize,
    /// A pool's size as a share of its radius: how soft the edges of what blocks it are.
    pub pool_size: f32,
    /// A cone's size (m).
    pub cone_size: f32,
}

impl Default for LampLooks {
    fn default() -> Self {
        Self {
            shadowed_spotlights: 2,
            pool_size: 0.08,
            cone_size: 0.3,
        }
    }
}

/// A Bevy light's intensity (lumens) that draws a white surface facing it as bright as
/// `intensity` (brightness at 1 m, `kyper_sim::Lamp`): Bevy divides lumens by 4π for its
/// luminous intensity, and Lambert divides by π (the exposure is 1, `crate::camera`).
fn bevy_intensity(intensity: f32) -> f32 {
    intensity * 4.0 * PI * PI
}

/// How high (m) over the plane a flare's light shines from, so it falls on the tops of the
/// rocks around it, which are what the views see. What blocks it stays the plane's.
const FLARE_LIGHT_HEIGHT: f32 = 5.0;

/// The Bevy lights of a sim `LightSource`, children of its owner.
#[derive(Component, Debug)]
struct SimLightLamps {
    pool: Entity,
    cone: Entity,
}

/// The sim's cone of a `SimLightLamps`.
#[derive(Component, Debug)]
struct SimCone;

/// Keep a `PointLight` and a `SpotLight` on everything with a `LightSource`, shaped as its
/// pool and cone, in its owner's colour. Not on mines: their warning light blinks, so the
/// client draws it (`render::blink_mines`). They keep off their owner's render layers
/// (`PropagateOver`), so views that don't draw the owner get its light.
fn shine_sim_lights(
    mut commands: Commands,
    looks: Res<LampLooks>,
    sources: Query<
        (
            Entity,
            &LightSource,
            &GlobalTransform,
            Option<&SimLightLamps>,
            Option<&SentryStance>,
            Has<Flare>,
            Option<&Machine>,
        ),
        Without<Mine>,
    >,
    switched_off: Query<(Entity, &SimLightLamps), Without<LightSource>>,
    mut pools: Query<(&mut PointLight, &mut PlaneLamp), Without<SpotLight>>,
    mut cones: Query<(&mut SpotLight, &mut PlaneLamp, &mut Transform), Without<PointLight>>,
) {
    for (owner, lamps) in &switched_off {
        commands.entity(lamps.pool).despawn();
        commands.entity(lamps.cone).despawn();
        commands.entity(owner).remove::<SimLightLamps>();
    }
    for (owner, source, owner_transform, lamps, stance, flare, machine) in &sources {
        let lamps = match lamps {
            Some(lamps) => lamps,
            None => {
                let pool = commands
                    .spawn((
                        Name::new("Pool light"),
                        PointLight::default(),
                        PlaneLamp::default(),
                        PropagateOver::<RenderLayers>::default(),
                        Transform::from_xyz(0.0, 0.0, if flare { FLARE_LIGHT_HEIGHT } else { 0.0 }),
                        ChildOf(owner),
                    ))
                    .id();
                let cone = commands
                    .spawn((
                        Name::new("Cone light"),
                        SpotLight::default(),
                        SimCone,
                        PlaneLamp::default(),
                        PropagateOver::<RenderLayers>::default(),
                        ChildOf(owner),
                    ))
                    .id();
                commands.entity(owner).insert(SimLightLamps { pool, cone });
                continue;
            }
        };
        let kind = machine.map(|machine| machine.kind);
        let color = Color::LinearRgba(match (stance, flare, kind) {
            (Some(stance), _, _) => stance.light_color(),
            (None, true, _) => FLARE_LIGHT_COLOR,
            (None, false, Some(MachineKind::Rig(_))) => RIG_LIGHT_COLOR,
            (None, false, Some(MachineKind::CanisterDepot)) => DEPOT_LIGHT_COLOR,
            (None, false, Some(MachineKind::Synthesizer)) => SYNTHESIZER_LIGHT_COLOR,
            (None, false, Some(MachineKind::Sentry) | None) => SHIP_LIGHT_COLOR,
        });
        let to_local = owner_transform.rotation().inverse();
        if let (Ok((mut light, mut lamp)), Some(pool)) = (pools.get_mut(lamps.pool), source.pool())
        {
            // Lights have no `PartialEq`; Bevy extracts them every frame anyway.
            *light = PointLight {
                color,
                intensity: bevy_intensity(pool.intensity),
                range: pool.range,
                radius: looks.pool_size * source.pool_radius,
                shadow_maps_enabled: false,
                ..*light
            };
            lamp.set_if_neq(PlaneLamp {
                softening: pool.softening,
            });
        }
        if let (Ok((mut light, mut lamp, mut transform)), Some(cone)) =
            (cones.get_mut(lamps.cone), source.cone())
        {
            *light = SpotLight {
                color,
                intensity: bevy_intensity(cone.lamp.intensity),
                range: cone.lamp.range,
                radius: looks.cone_size,
                inner_angle: cone.inner_angle,
                outer_angle: cone.outer_angle,
                ..*light
            };
            lamp.set_if_neq(PlaneLamp {
                softening: cone.lamp.softening,
            });
            let along = to_local * cone.direction.extend(0.0);
            transform.set_if_neq(Transform::default().looking_to(along, Vec3::Z));
        }
    }
}

/// The `PointLight` a `LightPool` shines as: a child, so the pool's owner code moves and
/// fades the pool and the light follows.
#[derive(Component, Debug)]
struct PoolLamp(Entity);

/// A pool's light keeps off the render layers of what the pool belongs to, like
/// [`shine_sim_lights`]'s, unless the pool itself names its views (`Propagate`): then it is
/// a mark for them alone (`crate::discovery`).

fn light_pool_lamp(
    add: On<Add<LightPool>>,
    looks: Res<LampLooks>,
    pools: Query<(&LightPool, Has<Propagate<RenderLayers>>)>,
    mut commands: Commands,
) {
    let Ok((pool, names_its_views)) = pools.get(add.entity) else {
        return;
    };
    let lamp = commands
        .spawn((
            Name::new("Light pool light"),
            pool_light(pool, &looks),
            ChildOf(add.entity),
        ))
        .id();
    if !names_its_views {
        commands
            .entity(lamp)
            .insert(PropagateOver::<RenderLayers>::default());
    }
    commands.entity(add.entity).insert(PoolLamp(lamp));
}

/// A pool's light, shaped as the pool (`LightPool::lamp`). A pool that casts nothing hides
/// its light, so it takes no row.
fn pool_light(pool: &LightPool, looks: &LampLooks) -> (PointLight, PlaneLamp, Visibility) {
    let shape = pool.lamp();
    let light = PointLight {
        color: Color::LinearRgba(pool.color),
        intensity: bevy_intensity(shape.intensity),
        range: shape.range,
        radius: looks.pool_size * pool.radius,
        shadow_maps_enabled: false,
        ..default()
    };
    let visibility = if pool.brightness > 0.0 {
        Visibility::Inherited
    } else {
        Visibility::Hidden
    };
    let lamp = PlaneLamp {
        softening: shape.softening,
    };
    (light, lamp, visibility)
}

fn shine_light_pools(
    looks: Res<LampLooks>,
    pools: Query<(&LightPool, &PoolLamp), Changed<LightPool>>,
    mut lights: Query<(&mut PointLight, &mut PlaneLamp, &mut Visibility)>,
) {
    for (pool, lamp) in &pools {
        let Ok((mut light, mut plane_lamp, mut visibility)) = lights.get_mut(lamp.0) else {
            continue;
        };
        let (wanted_light, wanted_lamp, wanted_visibility) = pool_light(pool, &looks);
        *light = wanted_light;
        plane_lamp.set_if_neq(wanted_lamp);
        visibility.set_if_neq(wanted_visibility);
    }
}

/// Give a shadow map to the `LampLooks::shadowed_spotlights` sim cones that matter most:
/// bright and near a camera.
fn budget_shadow_maps(
    looks: Res<LampLooks>,
    mode: Res<GraphicsMode>,
    cameras: Query<&GlobalTransform, With<FollowCamera>>,
    mut cones: Query<(Entity, &GlobalTransform, &mut SpotLight), With<SimCone>>,
) {
    let cameras: Vec<Vec2> = cameras
        .iter()
        .map(|camera| camera.translation().truncate())
        .collect();
    let mut ranked: Vec<(Entity, f32)> = cones
        .iter()
        .map(|(entity, transform, light)| {
            let position = transform.translation().truncate();
            let nearest = cameras
                .iter()
                .map(|camera| camera.distance_squared(position))
                .fold(f32::INFINITY, f32::min);
            (entity, light.intensity / (1.0 + nearest))
        })
        .collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
    ranked.truncate(mode.shadowed_spotlights(looks.shadowed_spotlights));
    for (entity, _, mut light) in &mut cones {
        let shadowed = ranked.iter().any(|(chosen, _)| *chosen == entity);
        if light.shadow_maps_enabled != shadowed {
            light.shadow_maps_enabled = shadowed;
        }
    }
}

#[cfg(test)]
mod tests {
    use bevy::app::HierarchyPropagatePlugin;

    use super::*;

    /// A pool's light is on the layer of every view, whatever views draw its owner, but for one
    /// that names its views itself.
    #[test]
    fn a_pools_light_shines_in_views_that_do_not_draw_its_owner() {
        let mut app = App::new();
        app.init_resource::<LampLooks>()
            .add_plugins(HierarchyPropagatePlugin::<RenderLayers>::new(PostUpdate))
            .add_observer(light_pool_lamp);
        let only_view = RenderLayers::layer(3);
        let owner = app.world_mut().spawn(Propagate(RenderLayers::none())).id();
        let pool = LightPool {
            radius: 3.0,
            brightness: 1.0,
            color: LinearRgba::WHITE,
        };
        let glow = app.world_mut().spawn((pool, ChildOf(owner))).id();
        let mark = app
            .world_mut()
            .spawn((pool, Propagate(only_view.clone()), ChildOf(owner)))
            .id();
        app.update();
        let layers = |pool: Entity| {
            let lamp = app.world().get::<PoolLamp>(pool).unwrap().0;
            let layers = app.world().get::<RenderLayers>(lamp);
            layers.cloned().unwrap_or_default()
        };
        assert_eq!(layers(glow), RenderLayers::default());
        assert_eq!(layers(mark), only_view);
    }
}
