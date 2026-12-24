//! Drawing things by how clearly each local player sees them (PLAN §7.4). The sim's
//! [`Sight::clarity`] is 1 for what a ship sees, falls to 0 across the glimpse band beyond
//! its reach, and is 0 for what it doesn't see. Each view eases its own *drawn* clarity of
//! every observable towards it, so nothing pops when the sim's value jumps (into a shadow, or
//! in and out of view), and draws the observable faintly by it: darker, greyer and more
//! transparent, gone at 0.
//!
//! The drawn clarity reaches the GPU as the observable's [`MeshTag`], one byte per view,
//! which `render::apply_sight` propagates to its children. The scene and glow materials read
//! it (`lighting/visibility.wesl`): a ship's hull, turret, lamps and flames fade with it, and
//! so do its lights and light pools (`lamp_clarity`, for surfaces and the media grid).
//!
//! Tractor beams don't hide with their holder: each view draws those its ship has in view, by
//! their own [`BeamClarity`].

use avian2d::prelude::{Position, Rotation};
use bevy::{mesh::MeshTag, prelude::*};
use kyper_sim::prelude::*;

use crate::{
    camera::{MAX_VIEWS, PlayerView},
    render::RevealAll,
};

pub fn plugin(app: &mut App) {
    app.register_type::<GlimpseLooks>()
        .init_resource::<GlimpseLooks>()
        .add_observer(start_faded)
        .add_observer(add_beam_clarity)
        .add_systems(
            Update,
            (
                ease_drawn_clarity,
                ease_beam_clarity.run_if(any_with_component::<BeamClarity>),
            ),
        );
}

/// How faintly glimpsed things are drawn (F2).
#[derive(Resource, Reflect, Debug, Clone, PartialEq)]
#[reflect(Resource)]
pub struct GlimpseLooks {
    /// How long (s) the drawn clarity takes to go all the way from 0 to 1 or back. Keep it
    /// below `kyper_net::interest::LINGER_TICKS` (1 s): a ship leaving the band must fade
    /// out before the server stops sending it.
    pub ease_secs: f32,
    /// Share of its brightness a thing keeps as its clarity nears 0.
    pub faint_brightness: f32,
    /// Share of its saturation a thing keeps as its clarity nears 0.
    pub faint_saturation: f32,
    /// Below this clarity a thing turns transparent, linearly down to nothing at 0; above
    /// it, it is opaque.
    pub opaque_clarity: f32,
}

impl Default for GlimpseLooks {
    fn default() -> Self {
        Self {
            ease_secs: 0.4,
            faint_brightness: 0.3,
            faint_saturation: 0.25,
            opaque_clarity: 0.6,
        }
    }
}

impl GlimpseLooks {
    /// How opaque a thing at drawn `clarity` is. The shaders work it out themselves
    /// (`lighting/visibility.wesl`); this is for the tests.
    #[cfg(test)]
    pub fn opacity(&self, clarity: f32) -> f32 {
        (clarity / self.opaque_clarity.max(1e-3)).clamp(0.0, 1.0)
    }

    /// What the shaders read: faint brightness, faint saturation, opaque clarity.
    pub fn shader_params(&self) -> Vec4 {
        Vec4::new(
            self.faint_brightness,
            self.faint_saturation,
            self.opaque_clarity.max(1e-3),
            0.0,
        )
    }
}

/// How clearly each view draws an observable (0..1), by [`PlayerView::index`]. Eased towards
/// what the view's player sees ([`LocalSight::clarity`](crate::render::LocalSight)).
#[derive(Component, Debug, Default, Clone, Copy, PartialEq)]
pub struct DrawnClarity(pub [f32; MAX_VIEWS]);

impl DrawnClarity {
    /// The [`MeshTag`] the materials read: per view, a byte for how *faint* it is, so
    /// untagged meshes (everything else) are drawn clearly.
    pub fn mesh_tag(&self) -> MeshTag {
        let tag = self
            .0
            .iter()
            .enumerate()
            .map(|(view, clarity)| {
                let faint = ((1.0 - clarity.clamp(0.0, 1.0)) * 255.0).round() as u32;
                faint << (8 * view)
            })
            .fold(0, |tag, byte| tag | byte);
        MeshTag::new(tag)
    }
}

/// How clearly view `view` draws whatever carries `tag` (see [`DrawnClarity::mesh_tag`]).
/// The shaders read it (`visibility.wesl`); tests check the tags with it.
#[cfg(test)]
pub fn tag_clarity(tag: Option<&MeshTag>, view: usize) -> f32 {
    let Some(tag) = tag else {
        return 1.0;
    };
    let faint = (tag.value >> (8 * view)) & 0xff;
    1.0 - faint as f32 / 255.0
}

/// Moves `drawn` towards `target` at the rate that takes `ease_secs` from 0 to 1. Linear,
/// so a ship that drops out of view is gone after `ease_secs` at most.
pub fn eased(drawn: f32, target: f32, delta_secs: f32, ease_secs: f32) -> f32 {
    let step = delta_secs / ease_secs.max(1e-3);
    drawn + (target - drawn).clamp(-step, step)
}

/// Observables arrive undrawn and fade in, even if they arrive in plain view (sent by the
/// server once in the glimpse band, or spawned).
fn start_faded(add: On<Add<Observable>>, mut commands: Commands) {
    commands.entity(add.entity).insert(DrawnClarity::default());
}

/// Eases each view's drawn clarity of every observable towards how clearly its player sees
/// it. A view's own ship and everything while revealed (F4) are drawn fully at once.
pub(crate) fn ease_drawn_clarity(
    time: Res<Time>,
    looks: Res<GlimpseLooks>,
    reveal: Res<RevealAll>,
    views: Query<&PlayerView>,
    sights: Query<&Sight>,
    probes: Query<&Probe>,
    decoys: Query<&Decoy>,
    tugs: Query<&Tug>,
    mut observables: Query<(Entity, &mut DrawnClarity)>,
) {
    let delta = time.delta_secs();
    for (entity, mut drawn) in &mut observables {
        let mut next = [0.0; MAX_VIEWS];
        for view in &views {
            let Some(slot) = next.get_mut(view.index) else {
                continue;
            };
            // Its own ship, and the probes, decoys and collector drone it launched, wherever they are.
            let own = view.ship == entity
                || probes
                    .get(entity)
                    .is_ok_and(|probe| probe.owner == view.ship)
                || decoys
                    .get(entity)
                    .is_ok_and(|decoy| decoy.owner == view.ship)
                || tugs
                    .get(entity)
                    .is_ok_and(|tug| tug.is_collector_of(view.ship));
            *slot = if reveal.0 || own {
                1.0
            } else {
                let target = sights
                    .get(view.ship)
                    .map_or(0.0, |sight| sight.clarity(entity));
                eased(drawn.0[view.index], target, delta, looks.ease_secs)
            };
        }
        drawn.set_if_neq(DrawnClarity(next));
    }
}

/// How clearly each view draws a holder's tractor beam, by [`PlayerView::index`]: fully once
/// its ship has any part of the beam in view (`Surroundings::beam_shows`), whether or not it
/// sees the holder or the target.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub(crate) enum BeamClarity {
    /// There is no beam. One fired from here shows at once.
    Off,
    /// Eases towards 1 while the beam is in view and 0 while it isn't, so a beam at the edge
    /// of view doesn't flicker.
    On([f32; MAX_VIEWS]),
}

impl BeamClarity {
    pub(crate) fn of_view(&self, view: &PlayerView) -> f32 {
        match self {
            BeamClarity::Off => 0.0,
            BeamClarity::On(clarity) => clarity.get(view.index).copied().unwrap_or(0.0),
        }
    }
}

/// A holder may arrive with its beam on, once the server finds that beam in view: it fades in.
fn add_beam_clarity(add: On<Add<TractorBeam>>, mut commands: Commands) {
    commands
        .entity(add.entity)
        .insert(BeamClarity::On([0.0; MAX_VIEWS]));
}

/// Eases each view's clarity of every tractor beam. A view's own beam and everything while
/// revealed (F4) are drawn fully.
pub(crate) fn ease_beam_clarity(
    time: Res<Time>,
    looks: Res<GlimpseLooks>,
    reveal: Res<RevealAll>,
    config: Res<BeamConfig>,
    surroundings: Surroundings,
    views: Query<&PlayerView>,
    eyes: Query<(&Position, &Optics)>,
    bodies: Query<(&Position, &Rotation)>,
    mut holders: Query<(Entity, &TractorBeam, &Position, &mut BeamClarity)>,
) {
    for (holder, beam, from, mut clarity) in &mut holders {
        let Some(to) = beam.end(from.0, config.range, &bodies) else {
            clarity.set_if_neq(BeamClarity::Off);
            continue;
        };
        let mut next = [0.0; MAX_VIEWS];
        for view in &views {
            let Some(slot) = next.get_mut(view.index) else {
                continue;
            };
            let in_view = reveal.0
                || view.ship == holder
                || eyes.get(view.ship).is_ok_and(|(eye, optics)| {
                    surroundings.beam_shows(from.0, to, eye.0, optics.range)
                });
            let target = if in_view { 1.0 } else { 0.0 };
            *slot = match *clarity {
                BeamClarity::Off => target,
                BeamClarity::On(drawn) => eased(
                    drawn[view.index],
                    target,
                    time.delta_secs(),
                    looks.ease_secs,
                ),
            };
        }
        clarity.set_if_neq(BeamClarity::On(next));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tag_carries_each_views_clarity() {
        let drawn = DrawnClarity([1.0, 0.25]);
        let tag = drawn.mesh_tag();
        assert_eq!(tag_clarity(Some(&tag), 0), 1.0);
        assert!((tag_clarity(Some(&tag), 1) - 0.25).abs() < 0.01);
        assert_eq!(tag_clarity(None, 1), 1.0, "untagged things are clear");
        assert_eq!(DrawnClarity([1.0; MAX_VIEWS]).mesh_tag().value, 0);
    }

    #[test]
    fn easing_reaches_its_target_within_the_ease_time() {
        let looks = GlimpseLooks::default();
        let frame = 1.0 / 60.0;
        let mut drawn = 1.0;
        let mut secs = 0.0;
        while drawn > 0.0 {
            drawn = eased(drawn, 0.0, frame, looks.ease_secs);
            secs += frame;
        }
        assert!(secs <= looks.ease_secs + frame, "{secs}");
        assert!(
            secs < kyper_net::interest::LINGER_TICKS as f32 / kyper_sim::TICK_HZ as f32,
            "gone before the server stops sending it"
        );
    }

    /// A ship in sight of a local player, as the sim and this client run it: one frame per
    /// `app.update()` at 60 Hz (the sim ticks at 64 Hz in between).
    struct GlimpseScene {
        app: App,
        observer: Entity,
        target: Entity,
    }

    fn glimpse_scene() -> GlimpseScene {
        use std::time::Duration;

        use bevy::time::TimeUpdateStrategy;
        use kyper_sim::asteroid::{AsteroidFieldConfig, asteroid_bundle};
        use kyper_sim::{SimPlugin, prelude::*};

        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            TransformPlugin,
            SimPlugin::default(),
            plugin,
        ))
        .init_resource::<RevealAll>()
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
            1.0 / 60.0,
        )))
        .insert_resource(MatchSettings {
            ai_count: 0,
            seed: Some(1),
            ..default()
        });
        app.finish();
        app.cleanup();
        app.world_mut()
            .resource_mut::<NextState<MatchState>>()
            .set(MatchState::Running);
        app.update();
        // An empty field but for one rock; the star towards +X, so it shades the area left
        // of it.
        let field: Vec<Entity> = app
            .world_mut()
            .query_filtered::<Entity, Or<(
                With<Asteroid>,
                With<Observable>,
                With<Derelict>,
                With<FogCloud>,
            )>>()
            .iter(app.world())
            .collect();
        for entity in field {
            app.world_mut().despawn(entity);
        }
        app.world_mut().resource_mut::<LightConfig>().star_azimuth = 0.0;
        let rock_config = app.world().resource::<AsteroidFieldConfig>().clone();
        let shape = AsteroidShape::procedural(RockFamily::Boulder, 7, 4.0);
        app.world_mut().spawn(asteroid_bundle(
            shape,
            &rock_config,
            Vec2::new(10.0, 0.0),
            0.0,
        ));
        let ship_config = app.world().resource::<ShipConfig>().clone();
        let [observer, target] = [Vec2::new(4.0, 20.0), Vec2::new(4.0, -12.0)].map(|at| {
            let mut commands = app.world_mut().commands();
            spawn_ship(&mut commands, &ship_config, at)
        });
        app.world_mut().spawn(PlayerView {
            index: 0,
            ship: observer,
        });
        GlimpseScene {
            app,
            observer,
            target,
        }
    }

    impl GlimpseScene {
        fn place(&mut self, ship: Entity, at: Vec2) {
            use avian2d::prelude::Position;
            self.app
                .world_mut()
                .entity_mut(ship)
                .insert((Position(at), Transform::from_translation(at.extend(0.0))));
        }

        /// One frame; how opaque the view draws the target.
        fn frame(&mut self) -> f32 {
            self.app.update();
            let drawn = self.app.world().get::<DrawnClarity>(self.target).unwrap();
            GlimpseLooks::default().opacity(drawn.0[0])
        }

        /// Flies `ship` from `from` to `to` over `secs`, a frame at a time, and returns how
        /// opaque the target is drawn each frame, then for another second.
        fn fly(&mut self, ship: Entity, from: Vec2, to: Vec2, secs: f32) -> Vec<f32> {
            let frames = (secs * 60.0) as usize;
            let mut opacities = Vec::new();
            for frame in 0..=frames + 60 {
                let along = (frame as f32 / frames as f32).min(1.0);
                self.place(ship, from.lerp(to, along));
                opacities.push(self.frame());
            }
            opacities
        }
    }

    /// Largest change of opacity from one 60 Hz frame to the next.
    const MAX_STEP: f32 = 0.08;

    fn assert_no_jumps(opacities: &[f32], what: &str) {
        for pair in opacities.windows(2) {
            assert!(
                (pair[1] - pair[0]).abs() <= MAX_STEP,
                "{what}: jumps from {} to {}",
                pair[0],
                pair[1]
            );
        }
    }

    /// A ship slipping into a rock's shadow 20 m from the observer (reach 15 m there, band
    /// to 22.5 m) and out again, then the observer backing off across the band's edge:
    /// the sim's clarity jumps at the shadow's edge, the drawn opacity doesn't.
    #[test]
    fn a_ship_crossing_a_shadow_edge_or_the_band_edge_fades_without_jumps() {
        let mut scene = glimpse_scene();
        let (observer, target) = (scene.observer, scene.target);
        let lit = Vec2::new(4.0, -12.0);
        let shadowed = Vec2::new(4.0, 0.0);
        let settled = scene.fly(target, lit, lit, 0.5);
        assert_eq!(settled.last(), Some(&1.0), "lit, faded in");

        let into_shadow = scene.fly(target, lit, shadowed, 1.0);
        assert_no_jumps(&into_shadow, "into the shadow");
        let glimpsed = *into_shadow.last().unwrap();
        assert!(glimpsed > 0.0 && glimpsed < 1.0, "glimpsed: {glimpsed}");

        let away = scene.fly(observer, Vec2::new(4.0, 20.0), Vec2::new(4.0, 30.0), 1.0);
        assert_no_jumps(&away, "across the band's edge");
        assert_eq!(away.last(), Some(&0.0), "beyond the band");

        let back = scene.fly(observer, Vec2::new(4.0, 30.0), Vec2::new(4.0, 12.0), 0.5);
        assert_no_jumps(&back, "back within the reach");
        assert_eq!(back.last(), Some(&1.0));

        let out_of_shadow = scene.fly(target, shadowed, lit, 0.3);
        assert_no_jumps(&out_of_shadow, "out of the shadow");
    }

    /// A rival behind the rock fires its beam: past the rock, where the observer has part of
    /// it in view, then along the rock's far side, where it hasn't.
    #[test]
    fn a_beam_in_view_is_drawn_without_its_hidden_holder() {
        let mut scene = glimpse_scene();
        let (observer, rival) = (scene.observer, scene.target);
        let view = PlayerView {
            index: 0,
            ship: observer,
        };
        // The rock (4 m) is at (10, 0).
        scene.place(observer, Vec2::new(-15.0, 0.0));
        scene.place(rival, Vec2::new(20.0, 0.0));
        let mut fire = |aim: Option<Vec2>| {
            scene.app.world_mut().entity_mut(rival).insert(ShipInput {
                aim: aim.unwrap_or(Vec2::X),
                beam: aim.is_some(),
                ..default()
            });
            // Time for the turret to turn and the clarity to ease.
            for _ in 0..150 {
                assert_eq!(scene.frame(), 0.0, "the rival stays hidden");
            }
            let world = scene.app.world();
            world.get::<BeamClarity>(rival).unwrap().of_view(&view)
        };
        assert_eq!(fire(None), 0.0, "no beam");
        assert_eq!(fire(Some(Vec2::Y)), 1.0, "partly in view");
        assert_eq!(fire(Some(Vec2::X)), 0.0, "wholly behind the rock");
        assert_eq!(fire(Some(Vec2::Y)), 1.0);
        assert_eq!(fire(None), 0.0, "let go");
    }
}
