//! Welds: a body (a clamped ship, a machine) fixed onto an asteroid with a
//! `FixedJoint`.
//!
//! The [`Weld`] is part of the body's state, so it replicates with it. The joint entity
//! is derived from it on every instance ([`sync_weld_joints`]), which gives network
//! clients the same weld as the server: towing the rock carries the body along, and a
//! weld pulled too hard breaks in prediction too.

use avian2d::prelude::*;
use bevy::{ecs::entity::MapEntities, prelude::*};
use serde::{Deserialize, Serialize};

use crate::SimSet;
use crate::asteroid::Asteroid;
use crate::clamp::Clamp;
use crate::machine::Machine;
use crate::slice::CrossSection;

/// What a body is fixed onto, and how it lies there. It is welded onto a rock with a joint; a
/// moored canister ([`crate::mooring`]) is carried along by a rock or a floating machine.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Weld {
    pub base: Entity,
    /// The body's position in the base's space.
    pub anchor: Vec2,
    /// The body's rotation (rad) relative to the base.
    pub angle: f32,
}

impl Weld {
    /// How much further (m) than at welding a body may stand off its rock before the weld
    /// lets go. Bodies are welded 0.05 m off the surface, and a chip is at least
    /// `AsteroidFieldConfig::min_chip_depth` (0.2 m) deep, so a chip under the body
    /// knocks it loose while one beside it does not.
    const MAX_GAP: f32 = 0.15;

    /// A weld onto `base`, which is at `base_pose`, that holds the body in its current pose.
    pub fn new(base: Entity, base_pose: Isometry2d, body: Isometry2d) -> Self {
        let frame = base_pose.inverse() * body;
        Self {
            base,
            anchor: frame.translation,
            angle: frame.rotation.as_radians(),
        }
    }

    /// Whether the rock with this cross-section still holds up a body standing
    /// `half_height` from its centre to its bottom. Chips keep the rock's frame, so the
    /// anchor stays put while the surface under it may recede.
    pub fn is_held_by(&self, rock: &CrossSection, half_height: f32) -> bool {
        rock.nearest_surface(self.anchor)
            .is_some_and(|(surface, _)| {
                surface.distance(self.anchor) - half_height <= Self::MAX_GAP
            })
    }

    /// Where the body is while its base is at `base_pose`.
    pub fn pose_on(&self, base_pose: Isometry2d) -> Isometry2d {
        base_pose * self.frame()
    }

    fn frame(&self) -> Isometry2d {
        Isometry2d::new(self.anchor, Rot2::radians(self.angle))
    }
}

impl MapEntities for Weld {
    fn map_entities<M: EntityMapper>(&mut self, mapper: &mut M) {
        self.base = mapper.get_mapped(self.base);
    }
}

/// On a weld's joint entity: the welded body. Local to each instance, never replicated.
#[derive(Component, Debug)]
#[relationship(relationship_target = WeldJoint)]
pub struct WeldJointOf(pub Entity);

/// On a welded body: its joint entity, despawned with the body.
#[derive(Component, Debug)]
#[relationship_target(relationship = WeldJointOf, linked_spawn)]
pub struct WeldJoint(Entity);

impl WeldJoint {
    pub fn joint(&self) -> Entity {
        self.0
    }
}

/// On a weld's joint entity: the weld it was made from, to tell when the body's differs.
#[derive(Component, Debug)]
struct JointWeld(Weld);

/// A body whose state says whether (and where) it is welded.
pub trait Welded: Component {
    fn weld(&self) -> Option<&Weld>;
}

pub(crate) fn plugin(app: &mut App) {
    // After gameplay decided this tick's welds and breaks, before physics steps.
    app.add_systems(
        FixedUpdate,
        (sync_weld_joints::<Clamp>, sync_weld_joints::<Machine>).after(SimSet::Gameplay),
    );
}

/// Gives each welded body the joint of its weld: spawns it for a new weld, despawns it for a
/// released one and replaces it when the weld changed. On a network client a rollback can swap
/// the weld the client predicted for the server's.
/// Waits for both bodies to have physics, which on a network client arrive with
/// replication.
fn sync_weld_joints<T: Welded>(
    mut commands: Commands,
    bodies: Query<(Entity, &T, Option<&WeldJoint>), With<RigidBody>>,
    joint_welds: Query<&JointWeld>,
    rigid_bodies: Query<(), With<RigidBody>>,
) {
    for (body, welded, joint) in &bodies {
        let weld = welded.weld();
        if let Some(joint) = joint {
            let joint_weld = joint_welds.get(joint.joint()).ok();
            if weld == joint_weld.map(|JointWeld(weld)| weld) {
                continue;
            }
            commands.entity(joint.joint()).despawn();
        }
        if let Some(weld) = weld
            && rigid_bodies.contains(weld.base)
        {
            commands.spawn((
                Name::new("Weld"),
                WeldJointOf(body),
                JointWeld(*weld),
                FixedJoint::new(weld.base, body).with_local_frame1(weld.frame()),
                JointForces::new(),
                JointCollisionDisabled,
            ));
        }
    }
}

/// How hard (N) and how long (ticks in a row) a weld may be pulled before it lets go. A
/// steady pull (a beam) breaks it; the jolt of a hit doesn't.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct WeldStrength {
    pub break_force: f32,
    pub break_ticks: u32,
}

/// How hard (N) a weld's joint was pulled in the last physics step, whatever pulled it.
pub(crate) fn joint_load(joint: Option<&WeldJoint>, joints: &Query<&JointForces>) -> f32 {
    joint
        .and_then(|joint| joints.get(joint.joint()).ok())
        .map_or(0.0, |forces| forces.force().length())
}

/// Whether a weld under a `pull` (N) still holds this tick: not pulled harder than `strength`
/// for too long (`strain_ticks` counts the ticks in a row it was), and the rock still there
/// under the body, which stands `half_height` from its centre to its bottom.
pub(crate) fn weld_holds(
    weld: &Weld,
    strain_ticks: &mut u32,
    strength: WeldStrength,
    half_height: f32,
    pull: f32,
    rocks: &Query<&CrossSection, With<Asteroid>>,
) -> bool {
    *strain_ticks = if pull > strength.break_force {
        *strain_ticks + 1
    } else {
        0
    };
    let held = rocks
        .get(weld.base)
        .is_ok_and(|rock| weld.is_held_by(rock, half_height));
    *strain_ticks < strength.break_ticks && held
}
