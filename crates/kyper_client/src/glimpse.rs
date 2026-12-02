//! Drawing things by how clearly each local player sees them (PLAN §7.4). The sim's
//! [`Sight::clarity`] is 1 for what a ship sees, falls to 0 across the glimpse band beyond
//! its reach, and is 0 for what it doesn't see. Each view eases its own *drawn* clarity of
//! every observable towards it, so nothing pops when the sim's value jumps (into a shadow, or
//! in and out of view), and draws the observable faintly by it: darker, greyer and more
//! transparent, gone at 0.
//!
//! The drawn clarity reaches the GPU as the observable's [`MeshTag`], one byte per view,
//! which `render::apply_sight` propagates to its children. The lit and glow materials and
//! the light pass read it: a ship's hull, turret, lamps and flames fade with it, and so do
//! its lights and light pools.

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
        .add_systems(Update, ease_drawn_clarity);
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
    /// How opaque a thing at drawn `clarity` is. `lit_material.wesl` and
    /// `glow_material.wesl` do the same.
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
    mut observables: Query<(Entity, &mut DrawnClarity)>,
) {
    let delta = time.delta_secs();
    for (entity, mut drawn) in &mut observables {
        let mut next = [0.0; MAX_VIEWS];
        for view in &views {
            let Some(slot) = next.get_mut(view.index) else {
                continue;
            };
            *slot = if reveal.0 || view.ship == entity {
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
}
