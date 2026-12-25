//! What all GPU particle effects (`bevy_hanabi`) share: each view draws its own copy of them.
//!
//! A view's player sees particles only where their ship has line of sight (PLAN §7.3), and
//! lit as their view draws the light. Both are in the media grid (`crate::lighting::MediaGrid`),
//! which has a part for each view. Materials can tell which view draws them, but a particle's
//! shader can't, so each view gets its own copy of an effect, on the view's own render layer, that
//! reads the view's part ([`InEachView`]).

use std::borrow::Cow;

use bevy::{camera::visibility::RenderLayers, prelude::*};
use bevy_hanabi::prelude::*;

use crate::camera::{FollowCamera, PlayerView, widest_view};
use crate::explosion::ExpiresAfter;
use crate::lighting::MEDIA_WGSL;

/// Name of the effects' property holding which view's part of the media grid to read.
pub(crate) const LIGHT_VIEW_PROPERTY: &str = "light_view";

/// Effects further than this (m) past what a view can show aren't drawn in it: room for how far
/// their particles fly, and for the camera to get there while they last.
const VIEW_MARGIN: f32 = 60.0;

pub fn plugin(app: &mut App) {
    app.add_systems(
        PostUpdate,
        place_in_views.before(EffectSystems::TickSpawners),
    );
}

/// A new particle effect, for every view near it. Without a parent, as its copies have none.
#[derive(Component)]
pub(crate) struct InEachView;

/// Gives each new effect to the first view near it, and a copy to every further one. One that is
/// near none is despawned. Without views (no match on), it stays as it is.
fn place_in_views(
    views: Query<(&PlayerView, &Transform), With<FollowCamera>>,
    mut effects: Query<
        (
            Entity,
            &Name,
            &ParticleEffect,
            &mut EffectProperties,
            &EffectMaterial,
            Option<&EffectSpawner>,
            &Transform,
            &ExpiresAfter,
        ),
        Added<InEachView>,
    >,
    mut commands: Commands,
) {
    if views.is_empty() {
        return;
    }
    let shown = widest_view(0.0) + VIEW_MARGIN;
    for (entity, name, effect, mut properties, material, spawner, transform, expires) in
        &mut effects
    {
        let mut near = views.iter().filter(|(_, camera)| {
            let offset = (transform.translation - camera.translation).truncate();
            offset.abs().cmple(shown).all()
        });
        let Some((first, _)) = near.next() else {
            commands.entity(entity).despawn();
            continue;
        };
        let place = |view: &PlayerView| {
            (
                RenderLayers::layer(PlayerView::own_layer(view.index)),
                (view.index as f32).into(),
            )
        };
        for (view, _) in near {
            let (layers, light_view) = place(view);
            let mut copy = commands.spawn((
                name.clone(),
                effect.clone(),
                properties
                    .clone()
                    .with_properties([(LIGHT_VIEW_PROPERTY.to_string(), light_view)]),
                material.clone(),
                *transform,
                ExpiresAfter(expires.0.clone()),
                layers,
            ));
            if let Some(spawner) = spawner {
                copy.insert(*spawner);
            }
        }
        let (layers, light_view) = place(first);
        properties.set(LIGHT_VIEW_PROPERTY, light_view);
        commands.entity(entity).insert(layers);
    }
}

/// Doesn't draw the particles the view's ship has no line of sight to. For effects that shine by
/// themselves; what the media grid lights reads it anyway (`crate::blast_dust`, `crate::smoke`).
/// The effect's first texture slot is the media grid (`BLAST_DUST_TEXTURE_SLOTS`).
#[derive(Debug, Clone, Copy, PartialEq, Reflect)]
pub(crate) struct CoveredOutOfSight {
    /// [`LIGHT_VIEW_PROPERTY`], from an attribute: properties don't reach the fragment shader.
    pub light_view: ExprHandle,
}

impl Modifier for CoveredOutOfSight {
    fn context(&self) -> ModifierContext {
        ModifierContext::Render
    }

    fn as_render(&self) -> Option<&dyn RenderModifier> {
        Some(self)
    }

    fn as_render_mut(&mut self) -> Option<&mut dyn RenderModifier> {
        Some(self)
    }

    fn attributes(&self) -> Cow<'_, [Attribute]> {
        Cow::Borrowed(&[Attribute::POSITION])
    }

    fn boxed_clone(&self) -> BoxedModifier {
        Box::new(*self)
    }

    fn apply(&self, _: &mut Module, _: &mut ShaderWriter) -> Result<(), ExprError> {
        Err(ExprError::TypeError(
            "CoveredOutOfSight only renders".to_string(),
        ))
    }
}

impl RenderModifier for CoveredOutOfSight {
    fn apply_render(
        &self,
        module: &mut Module,
        context: &mut RenderContext,
    ) -> Result<(), ExprError> {
        context.set_needs_particle_fragment();
        let light_view = context.eval(module, self.light_view)?;
        context.render_extra += MEDIA_WGSL;
        context.fragment_code += &format!(
            "color *= media_grid_in_sight(material_texture_0, material_sampler_0, \
             u32({light_view} + 0.5), particle.position.xy);\n"
        );
        Ok(())
    }

    fn boxed_render_clone(&self) -> Box<dyn RenderModifier> {
        Box::new(*self)
    }

    fn as_modifier(&self) -> &dyn Modifier {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Split-screen: each view near an effect draws one of its own that reads its own part of the
    /// media grid; one far from both draws none.
    #[test]
    fn each_view_near_an_effect_draws_its_own() {
        let mut app = App::new();
        app.add_systems(Update, place_in_views);
        for (index, x) in [0.0, 150.0].into_iter().enumerate() {
            app.world_mut().spawn((
                PlayerView {
                    index,
                    ship: Entity::PLACEHOLDER,
                },
                FollowCamera {
                    height: 0.0,
                    smoothing: 0.0,
                },
                Transform::from_xyz(x, 0.0, 70.0),
            ));
        }
        let mut shown_at = |x: f32| {
            let effect = app
                .world_mut()
                .spawn((
                    Name::new("Effect"),
                    ParticleEffect::new(Handle::default()),
                    EffectProperties::default(),
                    EffectMaterial::default(),
                    Transform::from_xyz(x, 0.0, 0.0),
                    ExpiresAfter(Timer::from_seconds(1.0, TimerMode::Once)),
                    InEachView,
                ))
                .id();
            app.update();
            let world = app.world_mut();
            let mut effects = world.query::<(Entity, &RenderLayers, &EffectProperties)>();
            let shown: Vec<_> = effects
                .iter(world)
                .map(|(entity, layers, properties)| {
                    let view = [0, 1]
                        .into_iter()
                        .find(|&view| *layers == RenderLayers::layer(PlayerView::own_layer(view)))
                        .expect("on one view's own layer");
                    let light_view = properties.get_stored(LIGHT_VIEW_PROPERTY);
                    assert_eq!(light_view, Some((view as f32).into()));
                    (view, entity)
                })
                .collect();
            for &(_, entity) in &shown {
                world.despawn(entity);
            }
            assert!(world.get_entity(effect).is_err(), "placed or gone");
            let mut views: Vec<usize> = shown.into_iter().map(|(view, _)| view).collect();
            views.sort();
            views
        };
        assert_eq!(shown_at(75.0), [0, 1]);
        let far = widest_view(0.0).x + VIEW_MARGIN;
        assert_eq!(shown_at(150.0 - far - 10.0), [0]);
        assert_eq!(shown_at(150.0 + far + 10.0), [0; 0]);
    }
}
